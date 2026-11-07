use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::ops::RangeBounds;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use Operation::*;
use keydo_stdx::rope::RopeSliceExt;
use parking_lot::Mutex;
use parking_lot::RwLock;
use ropey::RopeSlice;
use serde::Deserialize;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tree_house::InjectionLanguageMarker;
use tree_house::LanguageConfig as SyntaxConfig;
use tree_house::LanguageLoader;
use tree_house::Syntax as TreeHouseSyntax;
use tree_house::highlighter;
use tree_house::tree_sitter::InputEdit;
use tree_house::tree_sitter::Point;
use tree_house::tree_sitter::TreeCursor as TsTreeCursor;

pub mod config;

// Single source of truth for the tree-sitter / tree-house types that surface in keydo_core's
// public API. Re-exported here so plugins — and the rest of keydo_core — name them via
// `keydo_core::syntax::*` rather than depending on `tree-house` directly
pub use tree_house::Language;
pub use tree_house::TreeCursor;
pub use tree_house::highlighter::Highlight;
pub use tree_house::highlighter::HighlightEvent;
pub use tree_house::tree_sitter::Node;

use crate::syntax::config::Configuration;
use crate::syntax::config::FileType;
use crate::syntax::config::LanguageConfiguration;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;

/// Optional overrides for language-specific editor behavior.
///
/// Fields mirror [`crate::config::EditorConfig`]; use `None` to inherit the global value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EditorConfigOverride {
    /// Override `EditorConfig::indent_with_tabs`.
    pub indent_with_tabs: Option<bool>,
    /// Override `EditorConfig::tab_width`.
    pub tab_width: Option<u16>,
    /// Override `EditorConfig::text_width`.
    pub text_width: Option<u16>,
    /// Override `EditorConfig::soft_wrap`.
    pub soft_wrap: Option<SoftWrapConfigOverride>,
}

/// Optional overrides for [`crate::config::SoftWrapConfig`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SoftWrapConfigOverride {
    /// Override `SoftWrapConfig::enable`.
    pub enable: Option<bool>,
    /// Override `SoftWrapConfig::max_wrap`.
    pub max_wrap: Option<u16>,
    /// Override `SoftWrapConfig::max_indent_retain`.
    pub max_indent_retain: Option<u16>,
    /// Override `SoftWrapConfig::wrap_indicator`.
    pub wrap_indicator: Option<String>,
    /// Override `SoftWrapConfig::wrap_at_text_width`.
    pub wrap_at_text_width: Option<bool>,
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum SyntaxError {
    #[snafu(display("Failed to create new syntax"))]
    Syntax {
        error: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to update syntax"))]
    Update {
        error: String,
        #[snafu(implicit)]
        location: Location,
    },
}

pub struct Syntax {
    inner: TreeHouseSyntax,
}

const PARSE_TIMEOUT: Duration = Duration::from_millis(500); // half a second is pretty generous

pub type Highlighter<'a> = highlighter::Highlighter<'a, 'a, Loader>;

impl Syntax {
    pub fn new(
        source: RopeSlice,
        language: Language,
        loader: &Loader,
    ) -> Result<Self, SyntaxError> {
        let inner = tree_house::Syntax::new(source, language, PARSE_TIMEOUT, loader)
            .map_err(|e| SyntaxError::Syntax { error: e.to_string(), location: location!() })?;
        Ok(Self { inner })
    }

    pub fn highlighter<'a>(
        &'a self,
        source: RopeSlice<'a>,
        loader: &'a Loader,
        range: impl RangeBounds<u32>,
    ) -> Highlighter<'a> {
        Highlighter::new(&self.inner, source, loader, range)
    }

    pub fn update(
        &mut self,
        new_text: RopeSlice<'_>,
        edits: &[InputEdit],
        loader: &Loader,
    ) -> Result<(), SyntaxError> {
        self.inner
            .update(new_text, PARSE_TIMEOUT, edits, loader)
            .map_err(|e| SyntaxError::Update { error: e.to_string(), location: location!() })
    }

    // ── Tree access ─────────────────────────────────────────────────────────
    //
    // All offsets below are **byte** offsets, matching tree-sitter's native space.

    /// The root node of the document's primary syntax tree.
    pub fn root_node(&self) -> Node<'_> {
        self.inner.tree().root_node()
    }

    /// The smallest node whose span covers `byte_range` (injection-layer-aware).
    ///
    /// Pass `b..b` for "the node at byte `b`". Backs selection-expansion and match-pair motions.
    pub fn node_for_byte_range(&self, byte_range: Range<usize>) -> Option<Node<'_>> {
        self.inner.descendant_for_byte_range(byte_range.start as u32, byte_range.end as u32)
    }

    /// Like [`Syntax::node_for_byte_range`] but restricted to *named* nodes, skipping anonymous
    /// nodes such as punctuation and keywords.
    pub fn named_node_for_byte_range(&self, byte_range: Range<usize>) -> Option<Node<'_>> {
        self.inner.named_descendant_for_byte_range(byte_range.start as u32, byte_range.end as u32)
    }

    /// Leaf (terminal) nodes intersecting `byte_range`, yielded lazily in document order.
    ///
    /// The iterator borrows the parsed tree, so it is valid only while the buffer read guard is
    /// held. It applies no semantic filtering — callers narrow by `Node::is_named`,
    /// `Node::kind`, length, etc. Subtrees that do not intersect the range are pruned, so cost
    /// scales with the visible region rather than the whole document.
    pub fn leaf_nodes_in_byte_range<'a>(
        &'a self,
        byte_range: Range<usize>,
    ) -> impl Iterator<Item = Node<'a>> + 'a {
        let start = byte_range.start as u32;
        let end = byte_range.end as u32;
        LeafNodes {
            cursor: self.inner.tree_for_byte_range(start, end).walk(),
            start,
            end,
            done: false,
        }
    }

    /// An injection-aware cursor for manual, cross-layer traversal. The escape hatch for callers
    /// whose needs aren't covered by the query helpers above.
    pub fn walk(&self) -> TreeCursor<'_> {
        self.inner.walk()
    }
}

/// Lazy DFS over leaf nodes intersecting a byte range. See [`Syntax::leaf_nodes_in_byte_range`].
struct LeafNodes<'a> {
    cursor: TsTreeCursor<'a>,
    start: u32,
    end: u32,
    done: bool,
}

impl<'a> Iterator for LeafNodes<'a> {
    type Item = Node<'a>;

    fn next(&mut self) -> Option<Node<'a>> {
        while !self.done {
            let node = self.cursor.node();
            // Half-open overlap test against the target range.
            let overlaps = node.start_byte() < self.end && node.end_byte() > self.start;

            // Descend into overlapping internal nodes; non-overlapping subtrees are pruned by
            // simply not descending into them.
            if overlaps && self.cursor.goto_first_child() {
                continue;
            }

            // We're at a node we won't descend further: it's a leaf iff it has no children.
            let is_leaf = overlaps && node.child_count() == 0;

            // Post-visit advance: next sibling, else climb until a sibling exists or we exhaust
            // the tree.
            loop {
                if self.cursor.goto_next_sibling() {
                    break;
                }
                if !self.cursor.goto_parent() {
                    self.done = true;
                    break;
                }
            }

            if is_leaf {
                return Some(node);
            }
        }
        None
    }
}

/// Convert a node's byte span into the char range used by `Selection`/`Range`.
///
/// Bridges tree-sitter's byte space and keydo's char space; `text` must be the same buffer the
/// node was parsed from.
pub fn node_char_range(node: Node<'_>, text: RopeSlice<'_>) -> Range<usize> {
    text.byte_to_char(node.start_byte() as usize)..text.byte_to_char(node.end_byte() as usize)
}

#[derive(Debug)]
pub struct LanguageData {
    config: Arc<LanguageConfiguration>,
    syntax: OnceLock<Option<SyntaxConfig>>,
    /// The [`Scopes::generation`] the highlights resolve against; `u64::MAX` until they first do.
    configured_for: AtomicU64,
    configuring: Mutex<()>,
}

impl LanguageData {
    fn new(config: LanguageConfiguration) -> Self {
        Self {
            config: Arc::new(config),
            syntax: OnceLock::new(),
            configured_for: AtomicU64::new(u64::MAX),
            configuring: Mutex::new(()),
        }
    }

    pub fn config(&self) -> &Arc<LanguageConfiguration> {
        &self.config
    }

    /// Loads the grammar and compiles the highlights, injections and locals for the language.
    fn compile_syntax_config(
        config: &LanguageConfiguration,
    ) -> Result<Option<SyntaxConfig>, SyntaxConfigError> {
        let name = &config.name;
        let parser_name = config.grammar.as_deref().unwrap_or(name);
        let grammar =
            keydo_loader::grammar::runtime::get_language(parser_name).context(LoadGrammarSnafu)?;
        let Some(grammar) = grammar else {
            tracing::info!(
                "Skipping syntax config for '{name}' because the parser's shared library does not exist",
            );
            return Ok(None);
        };
        let highlight_query_text = read_query(name, "highlights.scm");
        if highlight_query_text.trim().is_empty() {
            tracing::warn!(
                "no highlight queries for '{name}': the grammar loaded but \
                 queries/{name}/highlights.scm was not found (or is empty) in any runtime dir \
                 {:?} — syntax highlighting will be disabled for this language",
                keydo_loader::runtime_dirs(),
            );
        }
        let injection_query_text = read_query(name, "injections.scm");
        let local_query_text = read_query(name, "locals.scm");
        let config = SyntaxConfig::new(
            grammar,
            &highlight_query_text,
            &injection_query_text,
            &local_query_text,
        )
        .map_err(|e| SyntaxConfigError::CompileSyntax {
            name: name.to_string(),
            error: e.to_string(),
            location: location!(),
        })?;

        Ok(Some(config))
    }

    fn syntax_config(&self, loader: &Loader) -> Option<&SyntaxConfig> {
        let config = self
            .syntax
            .get_or_init(|| {
                Self::compile_syntax_config(&self.config)
                    .map_err(|err| {
                        tracing::error!("Failed to compile syntax config: {err:?}");
                    })
                    .ok()
                    .flatten()
            })
            .as_ref()?;
        if self.configured_for.load(Ordering::Acquire) != loader.generation.load(Ordering::Acquire)
        {
            self.configure(config, loader);
        }
        Some(config)
    }

    /// Resolves the highlights against the loader's current scopes, one thread at a time.
    fn configure(&self, config: &SyntaxConfig, loader: &Loader) {
        let _configuring = self.configuring.lock();
        let scopes = loader.scopes.read();
        if self.configured_for.load(Ordering::Acquire) != scopes.generation {
            reconfigure_highlights(config, &scopes.names);
            self.configured_for.store(scopes.generation, Ordering::Release);
        }
    }
}

/// The scope names highlights resolve to indices of, and which setting of them this is.
#[derive(Debug, Default)]
struct Scopes {
    generation: u64,
    names: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Loader {
    languages: Vec<LanguageData>,
    languages_by_extension: HashMap<String, Language>,
    languages_by_shebang: HashMap<String, Language>,
    languages_glob_matcher: FileTypeGlobMatcher,
    scopes: RwLock<Scopes>,
    /// Mirrors [`Scopes::generation`], so a language can tell it is current without the lock.
    generation: AtomicU64,
}

pub type LoaderError = globset::Error;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum SyntaxLoaderError {
    #[snafu(display("Failed to load languages configuration"))]
    UserLangConfig {
        #[snafu(source(from(keydo_loader::config::ConfigError, Box::new)))]
        source: Box<keydo_loader::config::ConfigError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to build language glob matcher"))]
    Globset {
        source: globset::Error,
        #[snafu(implicit)]
        location: Location,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum SyntaxConfigError {
    #[snafu(display("Failed to load grammar"))]
    LoadGrammar {
        source: keydo_loader::grammar::runtime::GrammarRuntimeError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to compile highlights for '{name}'"))]
    CompileSyntax {
        name: String,
        error: String,
        #[snafu(implicit)]
        location: Location,
    },
}

impl Loader {
    pub fn new(config: Configuration) -> Result<Self, LoaderError> {
        let mut languages = Vec::with_capacity(config.language.len());
        let mut languages_by_extension = HashMap::new();
        let mut languages_by_shebang = HashMap::new();
        let mut file_type_globs = Vec::new();

        for config in config.language {
            let language = Language(languages.len() as u32);

            for file_type in &config.file_types {
                match file_type {
                    FileType::Extension(extension) => {
                        languages_by_extension.insert(extension.clone(), language);
                    }
                    FileType::Glob { glob } => {
                        file_type_globs.push(FileTypeGlob::new(glob.clone(), language)?);
                    }
                }
            }
            for shebang in &config.shebangs {
                languages_by_shebang.insert(shebang.clone(), language);
            }

            languages.push(LanguageData::new(config));
        }

        Ok(Self {
            languages,
            languages_by_extension,
            languages_by_shebang,
            languages_glob_matcher: FileTypeGlobMatcher::new(file_type_globs)?,
            scopes: RwLock::default(),
            generation: AtomicU64::default(),
        })
    }

    pub fn language(&self, lang: Language) -> &LanguageData {
        &self.languages[lang.idx()]
    }

    pub fn language_for_name(&self, name: impl PartialEq<String>) -> Option<Language> {
        self.languages
            .iter()
            .enumerate()
            .find_map(|(idx, config)| (name == config.config.name).then_some(Language(idx as u32)))
    }

    pub fn language_for_match(&self, text: RopeSlice) -> Option<Language> {
        // PERF: If the name matches up with the id, then this saves the need to do expensive regex.
        let shortcircuit = self.language_for_name(text);
        if shortcircuit.is_some() {
            return shortcircuit;
        }

        // If the name did not match up with a known id, then match on injection regex.

        let mut best_match_length = 0;
        let mut best_match_position = None;
        for (idx, data) in self.languages.iter().enumerate() {
            if let Some(injection_regex) = &data.config.injection_regex
                && let Some(mat) = injection_regex.find(text.regex_input())
            {
                let length = mat.end() - mat.start();
                if length > best_match_length {
                    best_match_position = Some(idx);
                    best_match_length = length;
                }
            }
        }

        best_match_position.map(|i| Language(i as u32))
    }

    pub fn language_for_filename(&self, path: &Path) -> Option<Language> {
        self.languages_glob_matcher.language_for_path(path).or_else(|| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .and_then(|extension| self.languages_by_extension.get(extension).copied())
        })
    }

    fn language_for_shebang_marker(&self, marker: RopeSlice) -> Option<Language> {
        let shebang: Cow<str> = marker.into();
        self.languages_by_shebang.get(shebang.as_ref()).copied()
    }

    pub fn language_for_shebang(&self, text: RopeSlice) -> Option<Language> {
        // NOTE: this is slightly different than the one for injection markers in tree-house. It
        // is anchored at the beginning.
        use keydo_stdx::rope::Regex;
        const SHEBANG: &str = r"^#!\s*(?:\S*[/\\](?:env\s+(?:\-\S+\s+)*)?)?([^\s\.\d]+)";
        static SHEBANG_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(SHEBANG).unwrap());

        let marker = SHEBANG_REGEX
            .captures_iter(regex_cursor::Input::new(text))
            .map(|cap| text.byte_slice(cap.get_group(1).unwrap().range()))
            .next()?;
        self.language_for_shebang_marker(marker)
    }

    /// Resolves highlights against `scopes` from here on; each language picks them up on its
    /// next use, so another thread can be highlighting while they change.
    pub fn set_scopes(&self, scopes: Vec<String>) {
        let mut current = self.scopes.write();
        current.generation += 1;
        current.names = scopes;
        self.generation.store(current.generation, Ordering::Release);
    }
}

impl LanguageLoader for Loader {
    fn language_for_marker(&self, marker: InjectionLanguageMarker) -> Option<Language> {
        match marker {
            InjectionLanguageMarker::Name(name) => self.language_for_name(name),
            InjectionLanguageMarker::Match(text) => self.language_for_match(text),
            InjectionLanguageMarker::Filename(text) => {
                let path: Cow<str> = text.into();
                self.language_for_filename(Path::new(path.as_ref()))
            }
            InjectionLanguageMarker::Shebang(text) => self.language_for_shebang_marker(text),
        }
    }

    fn get_config(&self, lang: Language) -> Option<&SyntaxConfig> {
        self.languages[lang.idx()].syntax_config(self)
    }
}

fn reconfigure_highlights(config: &SyntaxConfig, recognized_names: &[String]) {
    config.configure(move |capture_name| {
        let capture_parts: Vec<_> = capture_name.split('.').collect();

        let mut best_index = None;
        let mut best_match_len = 0;
        for (i, recognized_name) in recognized_names.iter().enumerate() {
            let mut len = 0;
            let mut matches = true;
            for (i, part) in recognized_name.split('.').enumerate() {
                match capture_parts.get(i) {
                    Some(capture_part) if *capture_part == part => len += 1,
                    _ => {
                        matches = false;
                        break;
                    }
                }
            }
            if matches && len > best_match_len {
                best_index = Some(i);
                best_match_len = len;
            }
        }
        best_index.map(|idx| Highlight::new(idx as u32))
    });
}

pub(crate) fn generate_input_edits(old_text: RopeSlice, changeset: &ChangeSet) -> Vec<InputEdit> {
    let mut old_pos = 0;
    let mut edits = Vec::new();

    if changeset.changes.is_empty() {
        return edits;
    }

    let mut iter = changeset.changes.iter().peekable();

    while let Some(change) = iter.next() {
        let len = match change {
            Delete(i) | Retain(i) => *i,
            Insert(_) => 0,
        };
        let mut old_end = old_pos + len;

        match change {
            Retain(_) => {}
            Delete(_) => {
                let start_byte = old_text.char_to_byte(old_pos) as u32;
                let old_end_byte = old_text.char_to_byte(old_end) as u32;

                edits.push(InputEdit {
                    start_byte,
                    old_end_byte,
                    new_end_byte: start_byte,
                    start_point: Point::ZERO,
                    old_end_point: Point::ZERO,
                    new_end_point: Point::ZERO,
                });
            }
            Insert(s) => {
                let start_byte = old_text.char_to_byte(old_pos) as u32;

                if let Some(Delete(len)) = iter.peek() {
                    old_end = old_pos + len;
                    let old_end_byte = old_text.char_to_byte(old_end) as u32;

                    iter.next();

                    edits.push(InputEdit {
                        start_byte,
                        old_end_byte,
                        new_end_byte: start_byte + s.len() as u32,
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                } else {
                    edits.push(InputEdit {
                        start_byte,
                        old_end_byte: start_byte,
                        new_end_byte: start_byte + s.len() as u32,
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                }
            }
        }
        old_pos = old_end;
    }
    edits
}

pub fn read_query(lang: &str, query_filename: &str) -> String {
    match keydo_loader::grammar::runtime::load_runtime_file(lang, query_filename) {
        Ok(text) => text,
        // A missing file is normal for optional queries (injections/locals) and is
        // surfaced for highlights by the caller; only louder IO failures are worth a log here.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            tracing::warn!("failed to read queries/{lang}/{query_filename}: {err}");
            String::new()
        }
    }
}

#[derive(Debug)]
struct FileTypeGlob {
    glob: globset::Glob,
    language: Language,
}

impl FileTypeGlob {
    fn new(glob: String, language: Language) -> Result<Self, globset::Error> {
        let glob = globset::Glob::new(&glob)?;
        Ok(Self { glob, language })
    }
}

#[derive(Debug, Default)]
struct FileTypeGlobMatcher {
    matcher: globset::GlobSet,
    file_types: Vec<FileTypeGlob>,
}

impl FileTypeGlobMatcher {
    fn new(file_types: Vec<FileTypeGlob>) -> Result<Self, globset::Error> {
        let mut builder = globset::GlobSetBuilder::new();
        for file_type in &file_types {
            builder.add(file_type.glob.clone());
        }

        Ok(Self { matcher: builder.build()?, file_types })
    }

    fn language_for_path(&self, path: &Path) -> Option<Language> {
        self.matcher
            .matches(path)
            .iter()
            .filter_map(|idx| self.file_types.get(*idx))
            .max_by_key(|file_type| file_type.glob.glob().len())
            .map(|file_type| file_type.language)
    }
}
