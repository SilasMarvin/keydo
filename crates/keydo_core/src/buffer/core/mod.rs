use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use encoding_rs as encoding;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
use keydo_types::WindowId;
use memchr::memchr;
use memchr::memchr_iter;
use parking_lot::Mutex;
use ropey::Rope;
use ropey::RopeBuilder;
use ropey::RopeSlice;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use url::Url;

use super::disk::FileReadError;
use super::disk::FileStamp;
use super::disk::OnDisk;
use super::disk::QueuedSave;
use super::disk::Reload;
use super::events::BufferEdit;
use super::save::cleanup;
use crate::config::EditorConfig;
use crate::config::FormatConfig;
use crate::diff;
use crate::editorconfig::EditorConfigProperties;
use crate::editorconfig::WhitespaceProperties;
use crate::extensions::Extensible;
use crate::extensions::Extensions;
use crate::format;
use crate::format::PendingFormat;
use crate::history::History;
use crate::history::Join;
use crate::history::RevisionId;
use crate::history::RevisionSelections;
use crate::indent::IndentSources;
use crate::indent::IndentStyle;
use crate::indent::Indentation;
use crate::line_ending::LineEnding;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::line_ending::auto_detect_line_ending;
use crate::mark::SalvageEntry;
use crate::mark::store::MarkStore;
use crate::mode::ModeId;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::selection::Selection;
use crate::syntax::Language;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::syntax::config::LanguageConfig;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum BufferBuilderError {
    #[snafu(display("Could not open {path:?}, which is not a regular file"))]
    #[non_exhaustive]
    IrregularFile {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    ReadingFile { source: FileReadError },

    #[snafu(display("Could not convert the URL {url} to a local file path"))]
    #[non_exhaustive]
    ConvertingURLToFilePath {
        #[snafu(implicit)]
        location: snafu::Location,
        url: Url,
    },
}

/// A refresh of the file at `path` that could not finish, and why.
#[derive(Debug, Snafu)]
#[snafu(display("Could not refresh {path:?}"))]
#[non_exhaustive]
pub struct BufferRefreshError {
    pub path: PathBuf,
    pub source: RefreshCause,
}

/// Why a [`BufferRefreshError`] happened, leaving out the file it names.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum RefreshCause {
    /// The file could not be read.
    #[snafu(transparent)]
    #[non_exhaustive]
    Reading { source: std::io::Error },

    #[snafu(display("The file is now binary"))]
    #[non_exhaustive]
    Binary,

    #[snafu(display("Could not apply what changed on disk"))]
    #[non_exhaustive]
    Applying { source: EditRejected },
}

#[derive(Debug, Snafu, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditRejected {
    /// The changes change nothing.
    #[snafu(display("The edit changes nothing"))]
    Empty,
    /// The buffer moved past the epoch the changes were measured at.
    #[snafu(display("The edit was made against epoch {base_epoch}, but the buffer is at {epoch}"))]
    #[non_exhaustive]
    Stale { base_epoch: u64, epoch: u64 },
    /// The changes do not fit the rope.
    #[snafu(display("The edit does not fit the buffer's text"))]
    DoesNotFit,
}

/// An undo or redo: the changes it applied, and the selection recorded for where it lands.
pub(crate) struct HistoryStep {
    pub(crate) changes: ChangeSet,
    pub(crate) selection: Option<(WindowId, Selection)>,
}

pub struct Buffer {
    pub(crate) id: BufferId,
    pub(crate) source: BufferSource,
    source_generation: u64,
    pub(crate) rope: Rope,
    pub(crate) line_ending: LineEnding,
    pub(crate) exists: bool,
    /// The file as it stood when the buffer last loaded or saved it.
    pub(crate) saved_stamp: Option<FileStamp>,
    pub(crate) encoding: &'static encoding::Encoding,
    pub(crate) has_bom: bool,
    pub(crate) language: Option<LanguageState>,
    pub(crate) indent: IndentSources,
    /// What `.editorconfig` said a save does to whitespace when the file was last read or moved.
    editorconfig_whitespace: WhitespaceProperties,
    pub(crate) tags: HashSet<&'static str>,
    pub(crate) history: History,
    /// Positions and ranges that track the text. Spliced in the same borrow as `rope`.
    marks: MarkStore,
    extensions: Extensions,
    /// Edits applied since the last drain, awaiting broadcast as `BufferEdited` events.
    pending_edits: Vec<super::events::BufferEdit>,
    lifetime: BufferLifetime,
    /// Serializes disk checks and writes without holding the text lock during I/O.
    saving: Arc<Mutex<()>>,
    pub(crate) queued_save: Option<Box<QueuedSave>>,
    /// The save waiting on its formatter.
    pub(crate) pending_format: Option<Box<PendingFormat>>,
    /// The last ticket a save's format was given.
    pub(crate) format_tickets: u64,
    /// What the last [`BufferModifiedChanged`](super::events::BufferModifiedChanged) said about
    /// this buffer.
    announced_modified: bool,
    last_access: Option<Touch>,
    last_edit: Option<Touch>,
}

/// When something last happened to a buffer, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Touch {
    pub at: Instant,
    /// A char offset, which follows later edits.
    pub position: usize,
}

/// How long a [`BufferStore`](super::store::BufferStore) keeps a buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BufferLifetime {
    /// Until something removes it.
    #[default]
    UntilRemoved,
    /// Until its last handle drops.
    WhileHeld,
}

impl Extensible for Buffer {
    fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.extensions
    }
}

#[non_exhaustive]
pub struct LanguageState {
    pub language: Language,
    pub config: Arc<LanguageConfig>,
    pub syntax: Option<Syntax>,
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum BufferSource {
    File { path: PathBuf, load: FileLoad },
    Memory { name: String },
}

impl BufferSource {
    /// The file it holds, if it holds one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File { path, .. } => Some(path),
            Self::Memory { .. } => None,
        }
    }

    /// Its file's path, relative to `root` when inside it, or a memory buffer's name.
    pub fn display_name(&self, root: &Path) -> Cow<'_, str> {
        match self {
            Self::File { path, .. } => path.strip_prefix(root).unwrap_or(path).to_string_lossy(),
            Self::Memory { name } => Cow::Borrowed(name),
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum FileLoad {
    Complete,
    Partial { line_range: Range<usize>, truncated: bool },
    Streaming { received: usize },
}

pub struct UnsetSource;

pub struct FileSource {
    path: PathBuf,
    load: FileLoad,
    max_bytes: Option<usize>,
}

pub struct MemorySource {
    name: String,
    rope: Rope,
    language: Option<Language>,
}

pub struct BufferBuilder<'a, S> {
    loader: Option<&'a LanguageRegistry>,
    tags: HashSet<&'static str>,
    lifetime: BufferLifetime,
    source: S,
}

impl<'a> Default for BufferBuilder<'a, UnsetSource> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> BufferBuilder<'a, UnsetSource> {
    pub fn new() -> Self {
        Self {
            loader: None,
            tags: HashSet::new(),
            lifetime: BufferLifetime::default(),
            source: UnsetSource,
        }
    }

    pub fn from_file(self, path: PathBuf) -> BufferBuilder<'a, FileSource> {
        BufferBuilder {
            loader: self.loader,
            tags: self.tags,
            lifetime: self.lifetime,
            source: FileSource { path, load: FileLoad::Complete, max_bytes: None },
        }
    }

    pub fn from_url(self, url: Url) -> Result<BufferBuilder<'a, FileSource>, BufferBuilderError> {
        let path = url.to_file_path().map_err(|_| BufferBuilderError::ConvertingURLToFilePath {
            location: location!(),
            url,
        })?;
        Ok(self.from_file(path))
    }

    pub fn from_rope(self, name: impl Into<String>, rope: Rope) -> BufferBuilder<'a, MemorySource> {
        BufferBuilder {
            loader: self.loader,
            tags: self.tags,
            lifetime: self.lifetime,
            source: MemorySource { name: name.into(), rope, language: None },
        }
    }

    pub fn scratch(self, name: impl Into<String>) -> BufferBuilder<'a, MemorySource> {
        BufferBuilder {
            loader: self.loader,
            tags: self.tags,
            lifetime: self.lifetime,
            source: MemorySource { name: name.into(), rope: Rope::new(), language: None },
        }
    }
}

impl<'a> BufferBuilder<'a, MemorySource> {
    pub fn with_language(mut self, language: Language) -> Self {
        self.source.language = Some(language);
        self
    }
}

impl<'a, S> BufferBuilder<'a, S> {
    pub fn with_languages(mut self, loader: &'a LanguageRegistry) -> Self {
        self.loader = Some(loader);
        self
    }

    pub fn with_tag(mut self, tag: &'static str) -> Self {
        self.tags.insert(tag);
        self
    }

    /// The store drops this buffer with its last handle instead of keeping it until removed.
    pub fn while_held(mut self) -> Self {
        self.lifetime = BufferLifetime::WhileHeld;
        self
    }
}

impl<'a> BufferBuilder<'a, FileSource> {
    pub fn with_line_range(mut self, line_range: Range<usize>) -> Self {
        self.source.load = FileLoad::Partial { line_range, truncated: false };
        self
    }

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.source.max_bytes = Some(max_bytes);
        self
    }

    pub fn build(self) -> Result<Buffer, BufferBuilderError> {
        let id = BufferId::new(rand::random());
        let path = self.source.path;

        if let Ok(metadata) = fs::metadata(&path)
            && !metadata.is_file()
        {
            return IrregularFileSnafu { path }.fail();
        }

        let mut file_load = self.source.load;
        let max_bytes = self.source.max_bytes;
        let on_disk = match &mut file_load {
            FileLoad::Complete | FileLoad::Streaming { .. } => OnDisk::read(&path),
            FileLoad::Partial { line_range, truncated } => OnDisk::read_with(&path, |file, enc| {
                let (rope, info, did_truncate, binary) =
                    from_reader_line_range(file, enc, line_range, max_bytes)?;
                *truncated = did_truncate;
                Ok((rope, info, binary))
            }),
        }?;
        let OnDisk { exists, rope, encoding, has_bom, stamp: saved_stamp, editorconfig } = on_disk;

        let language = self.loader.and_then(|loader| resolve_language(loader, &rope, Some(&path)));

        let source = BufferSource::File { path, load: file_load };

        let mut buffer = Buffer {
            id,
            source,
            source_generation: 0,
            rope,
            line_ending: NATIVE_LINE_ENDING,
            exists,
            saved_stamp,
            encoding,
            has_bom,
            language,
            indent: IndentSources::default(),
            editorconfig_whitespace: WhitespaceProperties::default(),
            tags: self.tags,
            history: History::default(),
            extensions: Extensions::new(),
            marks: MarkStore::new(),
            pending_edits: Vec::new(),
            lifetime: self.lifetime,
            saving: Arc::default(),
            queued_save: None,
            pending_format: None,
            format_tickets: 0,
            announced_modified: false,
            last_access: None,
            last_edit: None,
        };
        buffer.detect_settings(&editorconfig);
        Ok(buffer)
    }
}

impl<'a> BufferBuilder<'a, MemorySource> {
    pub fn build(self) -> Result<Buffer, BufferBuilderError> {
        let id = BufferId::new(rand::random());
        let name = self.source.name;
        let rope = self.source.rope;
        let language = self.loader.and_then(|loader| match self.source.language {
            Some(language) => language_state(loader, &rope, language),
            None => resolve_language(loader, &rope, None),
        });

        let source = BufferSource::Memory { name };

        let mut buffer = Buffer {
            id,
            source,
            source_generation: 0,
            rope,
            line_ending: NATIVE_LINE_ENDING,
            exists: false,
            saved_stamp: None,
            encoding: encoding::UTF_8,
            has_bom: false,
            language,
            indent: IndentSources::default(),
            editorconfig_whitespace: WhitespaceProperties::default(),
            tags: self.tags,
            history: History::default(),
            extensions: Extensions::new(),
            marks: MarkStore::new(),
            pending_edits: Vec::new(),
            lifetime: self.lifetime,
            saving: Arc::default(),
            queued_save: None,
            pending_format: None,
            format_tickets: 0,
            announced_modified: false,
            last_access: None,
            last_edit: None,
        };
        buffer.detect_settings(&EditorConfigProperties::default());
        Ok(buffer)
    }
}

impl Buffer {
    pub fn id(&self) -> BufferId {
        self.id
    }

    pub fn source(&self) -> &BufferSource {
        &self.source
    }

    /// Changes when this buffer takes a new path, even if the text stays the same.
    /// Compare alongside the buffer ID to discard results for a previous file.
    pub fn source_generation(&self) -> u64 {
        self.source_generation
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Whether the buffer's file is on disk.
    pub fn exists(&self) -> bool {
        self.exists
    }

    pub(crate) fn set_exists(&mut self, exists: bool) {
        self.exists = exists;
    }

    pub fn language(&self) -> Option<&LanguageState> {
        self.language.as_ref()
    }

    /// The text's syntax tree, when its language has a grammar.
    pub fn syntax(&self) -> Option<&Syntax> {
        self.language.as_ref()?.syntax.as_ref()
    }

    /// How the buffer is indented: its manual override, then its `.editorconfig`, then what its
    /// text uses, then its language's `indent`, then `editor`'s.
    pub fn indentation(&self, editor: &EditorConfig) -> Indentation {
        let language = self.language.as_ref().map(|state| state.config.indent).unwrap_or_default();
        self.indent.resolve(language, editor.indentation)
    }

    /// What a save does to the text before writing it: what `.editorconfig` says, then its
    /// language's `editor.format`, then `editor`'s.
    pub fn format_config(&self, editor: &EditorConfig) -> FormatConfig {
        let language = self.language.as_ref().map(|state| &*state.config);
        cleanup::resolve(self.editorconfig_whitespace, language, &editor.format)
    }

    /// Makes `style` the buffer's indent style over every other source, across reloads, until
    /// set back to `None`.
    pub fn set_indent_override(&mut self, style: Option<IndentStyle>) {
        self.indent.manual = style;
    }

    /// The indent style set with [`Self::set_indent_override`], if any.
    pub fn indent_override(&self) -> Option<IndentStyle> {
        self.indent.manual
    }

    /// When a window last showed the buffer or stopped showing it, and where the cursor was in the
    /// one that last stopped; 0 before any has.
    pub fn last_access(&self) -> Option<Touch> {
        self.last_access
    }

    /// When a window last edited, undid or redid something, and where. Edits no window made do
    /// not count: a reload from disk, a formatter's, or a language server's rename.
    pub fn last_edit(&self) -> Option<Touch> {
        self.last_edit
    }

    /// Notes that a window shows the buffer now, keeping where one last left it.
    pub(crate) fn record_shown(&mut self) {
        let position = self.last_access.map_or(0, |access| access.position);
        self.last_access = Some(Touch { at: Instant::now(), position });
    }

    /// Notes that `window` left the buffer with `selection`, which may not have followed the
    /// edits still waiting to be announced.
    pub(crate) fn record_left(
        &mut self,
        selection: &Selection,
        window: WindowId,
        cursor_between_chars: bool,
    ) {
        // The scratch buffer a window starts with is not in use until something is done there.
        let untouched = self.last_access.is_none() && self.last_edit.is_none();
        if untouched && self.rope.len_chars() == 0 && self.source.path().is_none() {
            return;
        }
        let mut selection = selection.clone();
        for edit in self.pending_edits.iter().filter(|edit| edit.window != Some(window)) {
            selection = selection.clamp_to(edit.changes.len()).map(&edit.changes);
        }
        let text = self.rope.slice(..);
        let primary = selection.clamp_to(text.len_chars()).primary();
        let position = if cursor_between_chars { primary.head } else { primary.cursor(text) };
        self.last_access = Some(Touch { at: Instant::now(), position });
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn marks(&self) -> &MarkStore {
        &self.marks
    }

    pub fn marks_mut(&mut self) -> &mut MarkStore {
        // The text cannot change while the store is borrowed, so this length stays right.
        self.marks.text_len = Some(self.rope.len_chars());
        &mut self.marks
    }

    pub fn builder<'a>() -> BufferBuilder<'a, UnsetSource> {
        BufferBuilder::new()
    }

    /// Whether the text differs from what was last loaded or saved.
    pub fn is_modified(&self) -> bool {
        self.history.is_modified()
    }

    /// Whether the buffer holds a whole file, so saving it cannot drop the file's other text.
    pub fn holds_whole_file(&self) -> bool {
        matches!(self.source, BufferSource::File { load: FileLoad::Complete, .. })
    }

    pub(crate) fn saving(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.saving)
    }

    pub(crate) fn adopt_file(
        &mut self,
        path: PathBuf,
        loader: &LanguageRegistry,
        editorconfig: &EditorConfigProperties,
    ) {
        let language = detect_language(loader, &self.rope, Some(&path));
        if self.language.as_ref().map(|state| state.language) != language {
            self.language = language.and_then(|lang| language_state(loader, &self.rope, lang));
        }
        self.set_file_source(path, FileLoad::Complete, editorconfig);
    }

    pub(crate) fn set_file_source(
        &mut self,
        path: PathBuf,
        load: FileLoad,
        editorconfig: &EditorConfigProperties,
    ) {
        if self.source.path() != Some(path.as_path()) {
            self.source_generation += 1;
        }
        self.source = BufferSource::File { path, load };
        self.take_editorconfig(editorconfig);
    }

    /// Reads the line ending and indentation from the text again, then takes in what
    /// `.editorconfig` says over them.
    fn detect_settings(&mut self, editorconfig: &EditorConfigProperties) {
        self.line_ending = auto_detect_line_ending(&self.rope).unwrap_or(NATIVE_LINE_ENDING);
        self.indent.detect(&self.rope);
        self.take_editorconfig(editorconfig);
    }

    /// Takes in what `.editorconfig` says about the buffer's file, keeping what it leaves unsaid
    /// about the line ending.
    fn take_editorconfig(&mut self, editorconfig: &EditorConfigProperties) {
        self.indent.take_editorconfig(editorconfig);
        self.editorconfig_whitespace = editorconfig.whitespace;
        if let Some(line_ending) = editorconfig.line_ending {
            self.line_ending = line_ending;
        }
    }

    pub fn lifetime(&self) -> BufferLifetime {
        self.lifetime
    }

    pub fn line_number_offset(&self) -> usize {
        match &self.source {
            BufferSource::File { load: FileLoad::Partial { line_range, .. }, .. } => {
                line_range.start
            }
            _ => 0,
        }
    }

    pub fn from_rope_with_source(
        source: BufferSource,
        rope: Rope,
        loader: Option<&LanguageRegistry>,
    ) -> Self {
        let exists = matches!(source, BufferSource::File { .. });
        let language = loader.and_then(|loader| {
            let path = match &source {
                BufferSource::File { path, .. } => Some(path.as_path()),
                BufferSource::Memory { .. } => None,
            };
            resolve_language(loader, &rope, path)
        });

        let mut buffer = Buffer {
            id: BufferId::new(rand::random()),
            source,
            source_generation: 0,
            rope,
            line_ending: NATIVE_LINE_ENDING,
            exists,
            saved_stamp: None,
            encoding: encoding::UTF_8,
            has_bom: false,
            language,
            indent: IndentSources::default(),
            editorconfig_whitespace: WhitespaceProperties::default(),
            tags: HashSet::new(),
            history: History::default(),
            extensions: Extensions::new(),
            marks: MarkStore::new(),
            pending_edits: Vec::new(),
            lifetime: BufferLifetime::default(),
            saving: Arc::default(),
            queued_save: None,
            pending_format: None,
            format_tickets: 0,
            announced_modified: false,
            last_access: None,
            last_edit: None,
        };
        buffer.detect_settings(&EditorConfigProperties::default());
        buffer
    }

    /// Applies `changes`, measured at `base_epoch`, as its own undo step that no window made.
    /// Returns the epoch the edit produced; exactly one `BufferEdited` carries that version.
    ///
    /// Editors showing this buffer keep a selection for the old text until the engine moves
    /// them, at the next settle or the end of the unit of work. Code in the same handler must
    /// not read an editor's positions against the new text, set its selection, or open a new
    /// editor on this buffer.
    pub fn apply(
        &mut self,
        changes: &ChangeSet,
        base_epoch: u64,
        loader: &LanguageRegistry,
    ) -> Result<u64, EditRejected> {
        let txn = Transaction::from(changes.clone());
        self.commit(&txn, base_epoch, None, None, Join::New, loader)
    }

    /// Applies `txn`'s changes, measured at `base_epoch`, commits them to history placed as
    /// `join` says, with the selections of the window that made them, and records the edit.
    /// Returns the epoch the edit produced. Ignores `txn.selection()`. [`Join::Amend`] requires
    /// that the last revision is `selections`' window's to amend ([`History::can_amend`]).
    pub(crate) fn commit(
        &mut self,
        txn: &Transaction,
        base_epoch: u64,
        selections: Option<RevisionSelections>,
        typed_in: Option<ModeId>,
        join: Join,
        loader: &LanguageRegistry,
    ) -> Result<u64, EditRejected> {
        self.check(txn, base_epoch)?;
        let pre_edit_rope = self.rope.clone();
        let salvage = self.change_text(txn, loader).ok_or(EditRejected::DoesNotFit)?;
        let by = selections.as_ref().map(|own| (own.window, cursor_in(&self.rope, &own.after)));
        let amended = self.history.current_revision();
        let revision = self.history.commit(txn, &pre_edit_rope, selections, salvage, join);
        if join == Join::Amend && revision != amended {
            // It cancelled that revision out, so no undo is left to put back what the two edits did
            // to the marks, such as hide one that grew over text only they ever held.
            let restore = self.history.undo_salvage(amended).to_vec();
            self.marks.restore(&restore);
        }
        self.record_edit(txn.changes().clone(), by, typed_in);
        Ok(self.history.mutation_epoch())
    }

    /// Whether `txn`, measured at `base_epoch`, would be accepted by [`Self::commit`].
    pub(crate) fn check(&self, txn: &Transaction, base_epoch: u64) -> Result<(), EditRejected> {
        ensure!(!txn.changes().is_empty(), EmptySnafu);
        let epoch = self.history.mutation_epoch();
        ensure!(epoch == base_epoch, StaleSnafu { base_epoch, epoch });
        ensure!(txn.changes().len() == self.rope.len_chars(), DoesNotFitSnafu);
        Ok(())
    }

    /// Folds the revisions `window` made since `since` into one ([`History::fold_since`]).
    pub(crate) fn fold_undo_since(&mut self, since: RevisionId, window: WindowId) {
        let restore = self.history.fold_since(since, window);
        self.marks.restore(&restore);
    }

    /// Undoes the current revision for the editor in `window`, or returns `None` at the root or
    /// when the inversion does not fit the rope.
    pub(crate) fn undo(
        &mut self,
        window: WindowId,
        loader: &LanguageRegistry,
    ) -> Option<HistoryStep> {
        let undone = self.history.current_revision();
        let inversion = self.history.peek_undo()?.clone();
        let cursor = self.history.selections(undone).map(|own| cursor_in(&self.rope, &own.after));
        let salvage = self.change_text(&inversion, loader)?;
        self.history.commit_undo();
        // The inversion destroyed positions of its own; redo will need them back.
        self.history.set_redo_salvage(undone, salvage);
        let restore = self.history.undo_salvage(undone).to_vec();
        self.marks.restore(&restore);
        let changes = inversion.changes().clone();
        let near = cursor.map_or(0, |cursor| changes.map_pos(cursor, Assoc::After));
        self.record_edit(changes.clone(), Some((window, near)), None);
        let selection = self.history.selections(undone).map(|own| (own.window, own.before.clone()));
        Some(HistoryStep { changes, selection })
    }

    /// Redoes the most recently undone revision for the editor in `window`, or returns `None` at
    /// the head or when it does not fit the rope.
    pub(crate) fn redo(
        &mut self,
        window: WindowId,
        loader: &LanguageRegistry,
    ) -> Option<HistoryStep> {
        let redone = self.history.peek_redo_revision()?;
        let txn = self.history.peek_redo().cloned().expect("a redo revision has a transaction");
        let salvage = self.change_text(&txn, loader)?;
        self.history.commit_redo();
        self.history.set_undo_salvage(redone, salvage);
        let restore = self.history.redo_salvage(redone).to_vec();
        self.marks.restore(&restore);
        let changes = txn.changes().clone();
        let near =
            self.history.selections(redone).map_or(0, |own| cursor_in(&self.rope, &own.after));
        self.record_edit(changes.clone(), Some((window, near)), None);
        let selection = self.history.selections(redone).map(|own| (own.window, own.after.clone()));
        Some(HistoryStep { changes, selection })
    }

    /// Applies `txn` to the rope, marks and syntax tree. Returns the marks it destroyed, or
    /// `None`, changing nothing, when it does not fit the rope.
    fn change_text(
        &mut self,
        txn: &Transaction,
        loader: &LanguageRegistry,
    ) -> Option<Vec<SalvageEntry>> {
        // Checked before the text is touched: syntax edits are generated first, and they index
        // the rope by the changeset's positions. Undo meets this too, after a reload.
        if txn.changes().len() != self.rope.len_chars() {
            return None;
        }
        let edits = self
            .language
            .as_ref()
            .and_then(|state| state.syntax.as_ref())
            .map(|_| crate::syntax::generate_input_edits(self.rope.slice(..), txn.changes()));

        if !txn.apply(&mut self.rope) {
            return None;
        }
        // Same borrow as the rope, so nothing can observe the two disagreeing.
        let salvage = self.marks.apply(txn.changes());

        if let Some(edits) = edits
            && let Some(state) = self.language.as_mut()
            && let Some(syntax) = state.syntax.as_mut()
            && let Err(err) = syntax.update(self.rope.slice(..), &edits, loader)
        {
            tracing::error!("{}", with_causes(&err));
        }

        Some(salvage)
    }

    /// Queue an applied transaction's `changes` for broadcast. Call **after** the history
    /// commit so `mutation_epoch` is the edit's version. `by` is the window that made it and where
    /// its primary cursor is after.
    fn record_edit(
        &mut self,
        changes: ChangeSet,
        by: Option<(WindowId, usize)>,
        typed_in: Option<ModeId>,
    ) {
        debug_assert!(typed_in.is_none() || by.is_some(), "only a window's editor types");
        for touch in [&mut self.last_access, &mut self.last_edit].into_iter().flatten() {
            touch.position = changes.map_pos(touch.position, Assoc::After);
        }
        if let Some((_, near)) = by
            && let Some(position) = end_of_change(&changes, near, self.rope.slice(..))
        {
            self.last_edit = Some(Touch { at: Instant::now(), position });
        }
        self.pending_edits.push(BufferEdit {
            buffer_id: self.id,
            changes,
            version: self.history.mutation_epoch(),
            window: by.map(|(window, _)| window),
            typed_in,
        });
    }

    /// Drain and return the queued edits, oldest first.
    pub(crate) fn take_pending_edits(&mut self) -> Vec<super::events::BufferEdit> {
        std::mem::take(&mut self.pending_edits)
    }

    /// Whether the buffer is now modified, when that differs from what was last announced.
    pub(crate) fn take_modified_change(&mut self) -> Option<bool> {
        let modified = self.is_modified();
        (modified != self.announced_modified).then(|| {
            self.announced_modified = modified;
            modified
        })
    }

    pub fn insert_tag(&mut self, tag: &'static str) {
        self.tags.insert(tag);
    }

    pub fn has_tag(&self, tag: &'static str) -> bool {
        self.tags.contains(tag)
    }

    /// Reloads the buffer from disk as one undoable edit. Memory buffers are a silent no-op.
    pub fn refresh_from_disk(
        &mut self,
        loader: &LanguageRegistry,
    ) -> Result<(), BufferRefreshError> {
        let BufferSource::File { path, .. } = &self.source else { return Ok(()) };
        let path = path.clone();
        let fail = |source| BufferRefreshError { path: path.clone(), source };
        let on_disk = OnDisk::read(&path).map_err(|err| {
            fail(match err {
                FileReadError::Reading { source, .. } => RefreshCause::Reading { source },
                FileReadError::Binary { .. } => RefreshCause::Binary,
            })
        })?;
        let reload = Reload::diffed(&self.rope, self.history.mutation_epoch(), on_disk);
        self.reload(reload, loader).map_err(|source| fail(RefreshCause::Applying { source }))?;
        Ok(())
    }

    /// Makes the text what was read from disk, as one undoable edit that counts as saved, and
    /// returns whether the text changed. A partial or streaming load becomes a complete one.
    pub fn reload(
        &mut self,
        reload: Reload,
        loader: &LanguageRegistry,
    ) -> Result<bool, EditRejected> {
        let Reload { on_disk, changes, base_epoch } = reload;
        let OnDisk { exists, rope, encoding, has_bom, stamp, editorconfig } = on_disk;
        let epoch = self.history.mutation_epoch();
        // Edited since it was diffed, so diffed again.
        let changes = if base_epoch == epoch { changes } else { diff::changes(&self.rope, &rope) };
        let changed = match self.apply(&changes, epoch, loader) {
            Ok(_) => true,
            Err(EditRejected::Empty) => false,
            // Left unsaved against the file, so the next look at it tries again.
            Err(err) => return Err(err),
        };
        let reloaded = self.history.seal_current();
        self.history.mark_saved(reloaded);
        // A save waiting to write predates the contents and file stamp just accepted from disk.
        let queued = self.queued_save.take().map(|save| save.dispatch);
        let pending = format::take_pending_save(self).map(|save| save.dispatch);
        if let Some(dispatch) = queued.or(pending) {
            let name = self.source.path().and_then(Path::file_name).unwrap_or_default();
            let name = name.to_string_lossy();
            let notice =
                Notification::warning(format!("{name} not saved. It was reloaded from disk"));
            dispatch.dispatch_event::<UserNotification>(notice);
        }

        if let BufferSource::File { load, .. } = &mut self.source {
            *load = FileLoad::Complete;
        }
        self.detect_settings(&editorconfig);
        self.exists = exists;
        self.saved_stamp = stamp;
        self.encoding = encoding;
        self.has_bom = has_bom;
        // An empty rope would render with the previous language (e.g. Rust), which is misleading.
        if !exists {
            self.language = None;
        } else if self.language.is_none()
            && let BufferSource::File { path, .. } = &self.source
        {
            self.language = resolve_language(loader, &self.rope, Some(path));
        }
        Ok(changed)
    }
}

/// The char `selection`'s primary cursor is on in `rope`.
fn cursor_in(rope: &Rope, selection: &Selection) -> usize {
    selection.clone().clamp_to(rope.len_chars()).primary().cursor(rope.slice(..))
}

/// Where the change nearest to `near` ends in `text`, which `changes` led to. One on a nearer line
/// is nearer, however many chars away.
fn end_of_change(changes: &ChangeSet, near: usize, text: RopeSlice<'_>) -> Option<usize> {
    let line = |at: usize| text.char_to_line(at.min(text.len_chars()));
    let apart =
        |start: usize, end: usize, at: usize| start.saturating_sub(at) + at.saturating_sub(end);
    let (mut added, mut removed) = (0, 0);
    changes
        .changes_iter()
        .map(|(from, to, text)| {
            let start = from + added - removed;
            added += text.map_or(0, |text| text.chars().count());
            removed += to - from;
            (start, to + added - removed)
        })
        .min_by_key(|&(start, end)| {
            (apart(line(start), line(end), line(near)), apart(start, end, near))
        })
        .map(|(_, end)| end)
}

const BUF_SIZE: usize = 8192;

/// Resolve the language for a buffer being loaded or refreshed.
fn resolve_language(
    loader: &LanguageRegistry,
    rope: &Rope,
    path: Option<&Path>,
) -> Option<LanguageState> {
    let language = detect_language(loader, rope, path)?;
    language_state(loader, rope, language)
}

/// The config of the language a buffer holding `rope` would take at `path`.
pub(crate) fn language_config_at(
    loader: &LanguageRegistry,
    rope: &Rope,
    path: &Path,
) -> Option<Arc<LanguageConfig>> {
    let language = detect_language(loader, rope, Some(path))?;
    Some(Arc::clone(loader.language(language).config()))
}

fn detect_language(
    loader: &LanguageRegistry,
    rope: &Rope,
    path: Option<&Path>,
) -> Option<Language> {
    path.and_then(|p| loader.language_for_filename(p))
        .or_else(|| loader.language_for_shebang(rope.slice(..)))
}

/// Build a [`LanguageState`] for an already-resolved language, parsing its syntax tree.
fn language_state(
    loader: &LanguageRegistry,
    rope: &Rope,
    language: Language,
) -> Option<LanguageState> {
    let syntax = match Syntax::new(rope.slice(..), language, loader) {
        Ok(syntax) => Some(syntax),
        Err(err) => {
            tracing::error!("{}", with_causes(&err));
            None
        }
    };
    Some(LanguageState { language, config: Arc::clone(loader.language(language).config()), syntax })
}

pub(crate) struct EncodingInfo {
    pub(crate) encoding: &'static encoding::Encoding,
    pub(crate) has_bom: bool,
}

/// Keep the sample for decoding. An incomplete UTF-8 sequence at EOF can be a legacy character.
fn read_and_detect_encoding<R: Read + ?Sized>(
    reader: &mut R,
    encoding_override: Option<&'static encoding::Encoding>,
    buf: &mut [u8],
    max_bytes: Option<usize>,
) -> Result<(EncodingInfo, encoding::Decoder, usize), io::Error> {
    let read_limit = max_bytes.map(|limit| limit.min(buf.len())).unwrap_or(buf.len());
    let mut read = 0;
    while read < read_limit {
        match reader.read(&mut buf[read..read_limit]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    // A byte order mark outranks a named encoding: the bytes say what they are.
    let (encoding, has_bom) = encoding::Encoding::for_bom(&buf[..read])
        .map(|(enc, _)| (enc, true))
        .or_else(|| encoding_override.map(|enc| (enc, false)))
        .unwrap_or_else(|| {
            let mut detector = chardetng::EncodingDetector::new();
            detector.feed(&buf[..read], read < read_limit);
            (detector.guess(None, true), false)
        });
    Ok((EncodingInfo { encoding, has_bom }, encoding.new_decoder(), read))
}

/// Decodes a stream of bytes into UTF-8, returning a `Rope` and the
/// encoding it was decoded as with BOM information. The optional `encoding`
/// parameter names the encoding of bytes without a byte order mark, in place of detection.
pub(crate) fn from_reader<R: Read + ?Sized>(
    reader: &mut R,
    encoding_override: Option<&'static encoding::Encoding>,
) -> Result<(Rope, EncodingInfo, bool), io::Error> {
    let mut buf = [0u8; BUF_SIZE];
    let mut buf_out = [0u8; BUF_SIZE];
    let mut builder = RopeBuilder::new();

    let (info, mut decoder, read) =
        read_and_detect_encoding(reader, encoding_override, &mut buf, None)?;
    let mut slice = &buf[..read];
    let mut is_empty = read == 0;

    let buf_str = unsafe { std::str::from_utf8_unchecked_mut(&mut buf_out[..]) };
    let mut total_written = 0usize;
    loop {
        let mut total_read = 0usize;

        loop {
            let (result, read, written, invalid) = decoder.decode_to_str(
                &slice[total_read..],
                &mut buf_str[total_written..],
                is_empty,
            );

            if memchr(0, &buf_str.as_bytes()[total_written..total_written + written]).is_some() {
                return Ok((Rope::new(), info, true));
            }
            if invalid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("The text is not valid {}", info.encoding.name()),
                ));
            }
            total_read += read;
            total_written += written;
            match result {
                encoding::CoderResult::InputEmpty => {
                    break;
                }
                encoding::CoderResult::OutputFull => {
                    builder.append(&buf_str[..total_written]);
                    total_written = 0;
                }
            }
        }

        if is_empty {
            builder.append(&buf_str[..total_written]);
            break;
        }

        let read = reader.read(&mut buf)?;
        slice = &buf[..read];
        is_empty = read == 0;
    }

    Ok((builder.finish(), info, false))
}

/// Decodes a stream of bytes into UTF-8, returning only the requested line range.
/// The returned bool indicates whether decoding stopped early because the end line or byte limit
/// was reached.
fn from_reader_line_range<R: Read + ?Sized>(
    reader: &mut R,
    encoding_override: Option<&'static encoding::Encoding>,
    line_range: &Range<usize>,
    max_bytes: Option<usize>,
) -> Result<(Rope, EncodingInfo, bool, bool), io::Error> {
    let mut buf = [0u8; BUF_SIZE];
    let mut buf_out = [0u8; BUF_SIZE];
    let mut builder = RopeBuilder::new();

    let (info, mut decoder, read) =
        read_and_detect_encoding(reader, encoding_override, &mut buf, max_bytes)?;
    let mut slice = &buf[..read];
    let mut is_empty = read == 0;
    let mut current_line = 0usize;
    let mut truncated = false;
    let mut remaining = max_bytes.map(|limit| limit.saturating_sub(read));

    let buf_str = unsafe { std::str::from_utf8_unchecked_mut(&mut buf_out[..]) };
    let mut total_written = 0usize;
    'outer: loop {
        let mut total_read = 0usize;

        loop {
            let (result, read, written, ..) = decoder.decode_to_str(
                &slice[total_read..],
                &mut buf_str[total_written..],
                is_empty,
            );

            if memchr(0, &buf_str.as_bytes()[total_written..total_written + written]).is_some() {
                return Ok((Rope::new(), info, false, true));
            }
            total_read += read;
            total_written += written;
            match result {
                encoding::CoderResult::InputEmpty => {
                    break;
                }
                encoding::CoderResult::OutputFull => {
                    let segment = &buf_str[..total_written];
                    if append_line_range_segment(
                        segment,
                        line_range,
                        &mut current_line,
                        &mut builder,
                    ) {
                        truncated = true;
                        break 'outer;
                    }
                    total_written = 0;
                }
            }
        }

        if is_empty {
            if total_written > 0 {
                let segment = &buf_str[..total_written];
                if append_line_range_segment(segment, line_range, &mut current_line, &mut builder) {
                    truncated = true;
                }
            }
            break;
        }

        if total_written > 0 {
            let segment = &buf_str[..total_written];
            if append_line_range_segment(segment, line_range, &mut current_line, &mut builder) {
                truncated = true;
                break;
            }
            total_written = 0;
        }

        if let Some(0) = remaining {
            let mut probe = [0u8; 1];
            match reader.read(&mut probe) {
                Ok(0) => {}
                Ok(_) | Err(_) => truncated = true,
            }
            break;
        }

        let read = match remaining {
            Some(limit) => {
                let read_len = buf.len().min(limit);
                reader.read(&mut buf[..read_len])?
            }
            None => reader.read(&mut buf)?,
        };
        if let Some(limit) = remaining.as_mut() {
            *limit = limit.saturating_sub(read);
        }
        slice = &buf[..read];
        is_empty = read == 0;
    }

    Ok((builder.finish(), info, truncated, false))
}

/// Appends the portion of a decoded segment that falls within the requested line range.
/// Returns true once we've consumed the requested end line.
fn append_line_range_segment(
    segment: &str,
    line_range: &Range<usize>,
    current_line: &mut usize,
    builder: &mut RopeBuilder,
) -> bool {
    let bytes = segment.as_bytes();
    let mut start_idx = 0usize;
    for idx in memchr_iter(b'\n', bytes) {
        let end_idx = idx + 1;
        if *current_line >= line_range.start && *current_line < line_range.end {
            builder.append(&segment[start_idx..end_idx]);
        }
        *current_line += 1;
        if *current_line >= line_range.end {
            return true;
        }
        start_idx = end_idx;
    }

    if start_idx < segment.len()
        && *current_line >= line_range.start
        && *current_line < line_range.end
    {
        builder.append(&segment[start_idx..]);
    }
    false
}

#[cfg(test)]
mod tests;
