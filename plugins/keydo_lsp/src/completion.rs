//! Completion: what could go where you are typing.
//!
//! Every server that completes is asked again on every keystroke, since ranges go stale and
//! servers need not narrow. Each answer replaces only its own server's offers in one list, which is
//! narrowed and ranked here across servers, so rows can reorder as later answers land.
//!
//! The popup is attached to the editor: the movement scheme binds its keys in the list's own mode,
//! where they lie over the editor's keys while it is up; every other key reaches the editor. Core
//! takes it down when the editor leaves the mode it was typing in, loses focus or is replaced.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

use gen_lsp_types::CompletionItem;
use gen_lsp_types::CompletionItemKind;
use gen_lsp_types::CompletionItemTextEdit;
use gen_lsp_types::CompletionParams;
use gen_lsp_types::CompletionRequest;
use gen_lsp_types::CompletionResolveRequest;
use gen_lsp_types::Documentation;
use gen_lsp_types::InsertTextFormat;
use gen_lsp_types::InsertTextMode;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::Position;
use gen_lsp_types::Range;
use gen_lsp_types::TextEdit;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::indent::Indentation;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::handle::ActiveHandle;
use keydo_core::window::handle::Handle;
use keydo_snippet::session::Indenting;
use keydo_types::BufferId;
use keydo_types::WindowId;
use nucleo::Config;
use nucleo::Matcher;
use nucleo::Utf32Str;
use nucleo::pattern::Atom;
use nucleo::pattern::AtomKind;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;
use ropey::RopeSlice;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply;
use crate::apply::Origin;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::signature::typed;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Feature;
use crate::wire::decode;
use crate::wire::markup::documentation_text;
use crate::wire::position::char_to_position;

/// The list's own mode, whose few bindings lie over the editor's while the list is up.
pub struct CompletionList;

impl Mode for CompletionList {
    const ID: &'static str = "keydo_lsp.completion_list";
    const TITLE: &'static str = "Completing";
    const DESCRIPTION: &'static str = "Choosing from a completion list.";
    type Widget = panel::CompletionPanel;
}

register_mode!(CompletionList);

/// The list chose an item whose documentation its server sends on request.
pub(crate) struct CompletionDocsWanted;

impl Event for CompletionDocsWanted {
    type Payload = WantedDocs;
    type Scope = InWindow;
}

pub(crate) struct WantedDocs {
    pub key: ItemKey,
    /// The item as the server sent it, handed back to it.
    pub item: Arc<CompletionItem>,
}

/// A server answered for an item's documentation.
pub(crate) struct CompletionDocsResolved;

impl Event for CompletionDocsResolved {
    type Payload = ResolvedDocs;
    type Scope = InWindow;
}

pub(crate) struct ResolvedDocs {
    pub asked_id: i64,
    pub key: ItemKey,
    pub documentation: Option<String>,
}

/// Identifies an item across refills of the list for one name, so its documentation is kept.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ItemKey {
    pub server: Arc<ServerKey>,
    pub label: String,
    /// Tells apart same-label items, such as overloads.
    pub detail: Option<String>,
}

/// One server answered a completion request.
pub(crate) struct CompletionResolved;

impl Event for CompletionResolved {
    type Payload = ResolvedCompletion;
    type Scope = InWindow;
}

pub(crate) struct ResolvedCompletion {
    pub server: Arc<ServerKey>,
    /// The request this answers; anything but the window's outstanding one is ignored.
    pub asked_id: i64,
    pub question: Question,
    /// Empty clears this server's offers: it looked and has nothing here, or it failed.
    pub items: Arc<[Item]>,
}

/// What a window asked for completions about, the same for every server asked.
#[derive(Clone, Copy)]
pub(crate) struct Question {
    /// The editor, in the mode the edit was typed in, that a new list opens over; `None` when
    /// the edit was not typed, which only refreshes a list already up.
    pub anchor: Option<ActiveHandle<Editor>>,
    pub asked: Origin,
    /// Where the cursor was; an answer for anywhere else is not about what is being typed.
    pub cursor: usize,
}

/// A server answered with the extra edits an accepted item left out.
pub(crate) struct CompletionImportsResolved;

impl Event for CompletionImportsResolved {
    type Payload = ResolvedImports;
    type Scope = InWindow;
}

pub(crate) struct ResolvedImports {
    /// The buffer and version at the accept, which the edits were measured against.
    pub accepted: Origin,
    /// Where the accepted name starts; only edits that end at or before it are applied.
    pub name_start: Position,
    pub edits: Vec<TextEdit>,
}

/// The extra edits in a `completionItem/resolve` answer, all refused if the item cannot be read.
pub(crate) fn extra_edits_of(result: Value) -> Result<Vec<TextEdit>, String> {
    let resolved: CompletionItem = decode::read(result)
        .ok_or_else(|| "The server sent back an item Keydo could not read".to_string())?;
    Ok(resolved.additional_text_edits.unwrap_or_default())
}

/// The edits that still land where the server meant once the name has gone in and the user may
/// have typed on: those ending at or before where the name starts, the same rule a stale list
/// accepts by.
pub(crate) fn landing_before(edits: &[TextEdit], name_start: Position) -> Vec<TextEdit> {
    let key = |at: Position| (at.line, at.character);
    edits.iter().filter(|edit| key(edit.range.end) <= key(name_start)).cloned().collect()
}

/// One thing that could be typed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The server that offered it, shared by every item in its answer.
    pub server: Arc<ServerKey>,
    /// What the row says.
    pub label: String,
    /// What the row says after the label, dimmer: the trait a method comes from, or its module.
    pub label_detail: Option<String>,
    /// What the typed letters are matched against, which is not always the label — a server
    /// offering `into(as Into)` wants that matched as `into`.
    pub filter: String,
    /// The type or signature, shown over its documentation.
    pub detail: Option<String>,
    /// What sort of thing it is, named beside the label.
    pub kind: Option<CompletionItemKind>,
    /// The span `text` replaces, when the server said; `None` means the name at the cursor.
    pub range: Option<Range>,
    pub text: String,
    /// `text` is a snippet, with tabstops to fill in.
    pub snippet: bool,
    /// Edits elsewhere in the file that go with it — the `use` line for a name being imported.
    pub additional: Vec<TextEdit>,
    /// The server left `additional` out, to send when the item is resolved.
    pub edits_left_out: bool,
    /// How `text`'s later lines are indented: like the line it goes in on unless the server
    /// says `asIs`.
    pub indenting: Indenting,
    /// What it is, in the server's prose, shown beside the list while it is chosen.
    pub documentation: Option<String>,
    /// The item as sent, handed back to `completionItem/resolve` for what the server left out.
    pub resolve: Option<Arc<CompletionItem>>,
    /// The server's pick for what is most likely wanted, shown first among the good matches.
    pub preselect: bool,
}

impl Item {
    pub(crate) fn key(&self) -> ItemKey {
        let (label, detail) = (self.label.clone(), self.detail.clone());
        ItemKey { server: Arc::clone(&self.server), label, detail }
    }
}

/// The items out of a `textDocument/completion` answer: `CompletionItem[] | CompletionList | null`,
/// in the server's ranking. That is its `sortText` order: the order it sent them in means nothing.
///
/// `isIncomplete` needs no handling: every keystroke asks again.
///
/// `server` answered; `resolves` is whether it said it fills items in on request.
pub(crate) fn items_of(result: Value, server: &Arc<ServerKey>, resolves: bool) -> Vec<Item> {
    let mut items: Vec<CompletionItem> = match result {
        Value::Object(mut list) => decode::items(list.remove("items").unwrap_or_default()),
        items => decode::items(items),
    }
    .unwrap_or_default();
    items.sort_by(|left, right| sort_text(left).cmp(sort_text(right)));
    items.into_iter().filter_map(|sent| item_of(sent, server, resolves)).collect()
}

/// What an item ranks by: its `sortText`, or its label when it has none.
fn sort_text(item: &CompletionItem) -> &str {
    item.sort_text.as_deref().unwrap_or(&item.label)
}

fn item_of(sent: CompletionItem, server: &Arc<ServerKey>, resolves: bool) -> Option<Item> {
    let label = sent.label.trim().to_string();
    if label.is_empty() {
        return None;
    }
    let documentation = sent.documentation.as_ref().and_then(documentation_of);
    let edits_left_out = sent.additional_text_edits.is_none();
    // Only what was left out is worth asking for.
    let resolve =
        (resolves && (edits_left_out || documentation.is_none())).then(|| Arc::new(sent.clone()));
    let CompletionItem {
        text_edit,
        insert_text,
        insert_text_format,
        filter_text,
        detail,
        kind,
        label_details,
        preselect,
        additional_text_edits,
        insert_text_mode,
        ..
    } = sent;
    // An `InsertReplaceEdit`'s `replace` spans the whole word.
    let (range, edit_text) = match text_edit {
        Some(CompletionItemTextEdit::TextEdit(edit)) => (Some(edit.range), Some(edit.new_text)),
        Some(CompletionItemTextEdit::InsertReplaceEdit(edit)) => {
            (Some(edit.replace), Some(edit.new_text))
        }
        None => (None, None),
    };
    Some(Item {
        server: Arc::clone(server),
        text: edit_text.or(insert_text).unwrap_or_else(|| label.clone()),
        snippet: insert_text_format == Some(InsertTextFormat::Snippet),
        filter: filter_text.unwrap_or_else(|| label.clone()),
        // Some servers say what the item is only in its label details.
        detail: detail
            .or_else(|| label_details.as_ref().and_then(|details| details.description.clone())),
        kind,
        label_detail: label_details
            .and_then(|details| details.detail)
            .map(|detail| detail.trim().to_string())
            .filter(|detail| !detail.is_empty()),
        label,
        range,
        additional: additional_text_edits.unwrap_or_default(),
        edits_left_out,
        // The client's default, as in VS Code, is to adjust.
        indenting: match insert_text_mode {
            Some(InsertTextMode::AsIs) => Indenting::AsIs,
            _ => Indenting::Adjusted,
        },
        documentation,
        resolve,
        preselect: preselect.unwrap_or(false),
    })
}

/// The item as its server sent it, when it left its extra edits out to send on request.
fn imports_left_out(item: &Item) -> Option<Arc<CompletionItem>> {
    item.resolve.clone().filter(|_| item.edits_left_out)
}

/// An item's documentation, as markdown.
fn documentation_of(documentation: &Documentation) -> Option<String> {
    let text = documentation_text(documentation);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// What `kind` is called beside a label.
fn kind_name(kind: CompletionItemKind) -> Option<&'static str> {
    Some(match kind {
        CompletionItemKind::Text => "text",
        CompletionItemKind::Method => "method",
        CompletionItemKind::Function => "function",
        CompletionItemKind::Constructor => "constructor",
        CompletionItemKind::Field => "field",
        CompletionItemKind::Variable => "variable",
        CompletionItemKind::Class => "class",
        CompletionItemKind::Interface => "interface",
        CompletionItemKind::Module => "module",
        CompletionItemKind::Property => "property",
        CompletionItemKind::Unit => "unit",
        CompletionItemKind::Value => "value",
        CompletionItemKind::Enum => "enum",
        CompletionItemKind::Keyword => "keyword",
        CompletionItemKind::Snippet => "snippet",
        CompletionItemKind::Color => "color",
        CompletionItemKind::File => "file",
        CompletionItemKind::Reference => "reference",
        CompletionItemKind::Folder => "folder",
        CompletionItemKind::EnumMember => "enum member",
        CompletionItemKind::Constant => "constant",
        CompletionItemKind::Struct => "struct",
        CompletionItemKind::Event => "event",
        CompletionItemKind::Operator => "operator",
        CompletionItemKind::TypeParameter => "type param",
        CompletionItemKind::Custom(_) => return None,
    })
}

/// How well an item fits the letters typed. Rows rank by: a weak match below every other, then
/// the servers' configured order, then the score, then the server's `preselect` pick, then the
/// shorter name once anything is typed, then the server's own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    /// Scored so low it is barely a match. A fuzzy matcher only rules out letters that do not
    /// appear in order; without this cut the second server's close matches would sit below
    /// the first's every stray one.
    pub weak: bool,
    pub preselect: bool,
    pub score: u16,
    /// How many characters the name is matched in, once anything is typed.
    pub length: usize,
}

impl Fit {
    /// Where a row with this fit sorts, lowest first. `server` is its server's place in the
    /// configured order and `index` its place in that server's ranking.
    pub(crate) fn rank(self, server: usize, index: usize) -> impl Ord {
        (self.weak, server, Reverse(self.score), !self.preselect, self.length, index)
    }
}

thread_local! {
    /// Reused: a matcher carries a sizeable scratch buffer.
    static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::new({
        let mut config = Config::DEFAULT;
        config.prefer_prefix = true;
        config
    }));
}

/// Which of `items` `typed` could be reaching for, and how well each fits, in `items`' order.
pub(crate) fn matching(items: &[Item], typed: &str) -> Vec<(Fit, usize)> {
    let pattern =
        Atom::new(typed, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy, false);
    // The cut Helix settled on, from nucleo's own scoring constants.
    let cut = 7 + typed.chars().count() as u32 * 14;
    MATCHER.with_borrow_mut(|matcher| {
        let mut buf = Vec::new();
        items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let score = pattern.score(Utf32Str::new(&item.filter, &mut buf), matcher)?;
                Some((
                    Fit {
                        weak: u32::from(score) <= cut,
                        preselect: item.preselect,
                        score,
                        // With nothing typed every item ties, and the server's order is the one.
                        length: if typed.is_empty() { 0 } else { item.filter.chars().count() },
                    },
                    index,
                ))
            })
            .collect()
    })
}

/// The graphemes of `label` that `typed` matches, as their indices.
fn matched_chars(label: &str, typed: &str) -> Vec<u32> {
    let pattern =
        Atom::new(typed, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy, false);
    MATCHER.with_borrow_mut(|matcher| {
        let mut buf = Vec::new();
        let mut indices = Vec::new();
        pattern.indices(Utf32Str::new(label, &mut buf), matcher, &mut indices);
        indices.sort_unstable();
        indices.dedup();
        indices
    })
}

/// The letters just typed, read back from `before` — the text up to the cursor.
///
/// A completion is reaching for a name, so the letters that count are the ones a name could be
/// made of. Anything else ends it.
pub(crate) fn typed_prefix(before: &str) -> String {
    before
        .chars()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// The edits accepting `item` makes; `name` is the name at the cursor now.
///
/// A stale answer (`!fresh`) replaces up to the cursor, from the item's own start when it is on
/// the name's line and not after it, else from the name's; only additional edits ending before
/// that are kept. Unless the item goes in as is, each of its lines after the first is indented by
/// `indent`, the cursor line's, then its own in the buffer's `indentation`; a snippet's lines are
/// indented as it expands.
pub(crate) fn edits_for(
    item: &Item,
    name: Range,
    fresh: bool,
    indent: &str,
    indentation: Indentation,
) -> Vec<TextEdit> {
    let key = |at: Position| (at.line, at.character);
    let range = match item.range {
        Some(range) if fresh => range,
        Some(range)
            if range.start.line == name.start.line && key(range.start) <= key(name.start) =>
        {
            Range { start: range.start, end: name.end }
        }
        _ => name,
    };
    let untouched = |edit: &&TextEdit| key(edit.range.end) <= key(range.start);
    let mut edits: Vec<TextEdit> =
        item.additional.iter().filter(|edit| fresh || untouched(edit)).cloned().collect();
    // A snippet is adjusted as it expands.
    let new_text = if item.indenting == Indenting::Adjusted && !item.snippet {
        adjust_indentation(&item.text, indent, indentation)
    } else {
        item.text.clone()
    };
    edits.push(TextEdit { range, new_text });
    edits
}

/// `text` with each line after the first indented by `indent` and then its own leading whitespace
/// rewritten in `indentation`'s style.
fn adjust_indentation(text: &str, indent: &str, indentation: Indentation) -> String {
    let mut adjusted = String::with_capacity(text.len());
    for (idx, line) in text.split('\n').enumerate() {
        if idx == 0 {
            adjusted.push_str(line);
            continue;
        }
        let (leading, rest) = indentation.reindent_leading(indent, line);
        adjusted.push('\n');
        adjusted.push_str(indent);
        adjusted.push_str(&leading);
        adjusted.push_str(rest);
    }
    adjusted
}

/// Where `previous`, by server and label, sits in `items`, or the top when it is gone.
pub(crate) fn reselect<'a>(
    items: impl IntoIterator<Item = &'a Item>,
    previous: Option<&Item>,
) -> usize {
    previous
        .and_then(|previous| {
            items
                .into_iter()
                .position(|item| item.server == previous.server && item.label == previous.label)
        })
        .unwrap_or(0)
}

/// What one server's answer does to its window: refreshes the list already `open` there, or
/// mounts a new one over `anchor` when it has a row to show.
pub(crate) enum Landing<L, A> {
    Refresh(L, panel::Bucket),
    Mount(A, Box<panel::CompletionPanel>),
}

/// Where `bucket`, asked about the name at `start`, goes; `None` leaves the window as it is.
pub(crate) fn landing<L, A>(
    open: Option<L>,
    anchor: Option<A>,
    bucket: panel::Bucket,
    start: usize,
    typed: &str,
) -> Option<Landing<L, A>> {
    if let Some(list) = open {
        return Some(Landing::Refresh(list, bucket));
    }
    let anchor = anchor?;
    let list = panel::CompletionPanel::new(bucket, start, typed);
    (!list.is_empty()).then(|| Landing::Mount(anchor, Box::new(list)))
}

/// A single character a name could be made of -- the shape that opens a list unprompted.
fn is_one_name_character(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(ch) if chars.next().is_none() && (ch.is_alphanumeric() || ch == '_'))
}

/// `text` as a trigger character, or `None` when it is a name character.
pub(crate) fn trigger_of(text: &str) -> Option<&str> {
    (!is_one_name_character(text)).then_some(text)
}

/// Whether a server with `caps` is asked for completions after `trigger` was typed. A trigger
/// asks only the servers that list it; `None`, a name being typed, asks every one that completes.
pub(crate) fn completes_after(caps: &Capabilities, trigger: Option<&str>) -> bool {
    caps.completion
        && trigger
            .is_none_or(|text| caps.completion_triggers.iter().any(|t| text.ends_with(t.as_str())))
}

/// Whether the cursor is still inside the name that starts at `anchor`.
///
/// False once it has moved before the name, or past something a name cannot contain.
pub(crate) fn still_completing(ctx: Ctx<'_, InWindow>, anchor: usize) -> bool {
    let Some((buffer_id, cursor)) = cursor_in_window(ctx) else { return false };
    let Some(buffer) = ctx.buffers().get(buffer_id) else { return false };
    let guard = buffer.read();
    cursor_still_in_name(guard.rope().slice(..), anchor, cursor)
}

/// Whether `cursor` is still inside the name that starts at `anchor` in `text`.
pub(crate) fn cursor_still_in_name(text: RopeSlice<'_>, anchor: usize, cursor: usize) -> bool {
    if cursor < anchor || anchor > text.len_chars() || cursor > text.len_chars() {
        return false;
    }
    text.slice(anchor..cursor).chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// The current window's active buffer and primary cursor.
fn cursor_in_window(ctx: Ctx<'_, InWindow>) -> Option<(BufferId, usize)> {
    let buffer_id = ctx.active_buffer_id()?;
    let selection = ctx.read_main::<Editor>()?.document().selection();
    let buffer = ctx.buffers().get(buffer_id)?;
    let guard = buffer.read();
    Some((buffer_id, selection.primary().cursor(guard.rope().slice(..))))
}

/// Takes the selected completion.
pub struct AcceptCompletion;

impl Action for AcceptCompletion {
    const ID: &'static str = "keydo_lsp.accept_completion";
    const TITLE: &'static str = "Accept Completion";
    const DESCRIPTION: &'static str = "Insert the selected completion.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(AcceptCompletion, crate::LspPlugin::accept_completion);

pub struct NextCompletion;

impl Action for NextCompletion {
    const ID: &'static str = "keydo_lsp.next_completion";
    const TITLE: &'static str = "Next Completion";
    const DESCRIPTION: &'static str = "Move down the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_action!(NextCompletion, in CompletionList, panel::CompletionPanel::select_next);

pub struct PrevCompletion;

impl Action for PrevCompletion {
    const ID: &'static str = "keydo_lsp.prev_completion";
    const TITLE: &'static str = "Previous Completion";
    const DESCRIPTION: &'static str = "Move up the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_action!(PrevCompletion, in CompletionList, panel::CompletionPanel::select_prev);

pub struct ScrollCompletionDocsDown;

impl Action for ScrollCompletionDocsDown {
    const ID: &'static str = "keydo_lsp.scroll_completion_docs_down";
    const TITLE: &'static str = "Scroll Completion Docs Down";
    const DESCRIPTION: &'static str =
        "Scroll the chosen completion's documentation down half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_action!(
    ScrollCompletionDocsDown,
    in CompletionList,
    panel::CompletionPanel::scroll_documentation_down
);

pub struct ScrollCompletionDocsUp;

impl Action for ScrollCompletionDocsUp {
    const ID: &'static str = "keydo_lsp.scroll_completion_docs_up";
    const TITLE: &'static str = "Scroll Completion Docs Up";
    const DESCRIPTION: &'static str =
        "Scroll the chosen completion's documentation up half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_action!(
    ScrollCompletionDocsUp,
    in CompletionList,
    panel::CompletionPanel::scroll_documentation_up
);

/// Closes the list without taking anything from it.
pub struct CancelCompletion;

impl Action for CancelCompletion {
    const ID: &'static str = "keydo_lsp.cancel_completion";
    const TITLE: &'static str = "Cancel Completion";
    const DESCRIPTION: &'static str = "Close the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(CancelCompletion, crate::LspPlugin::cancel_completion);

impl LspPlugin {
    /// A typed name character or server trigger, from a server that offers completion.
    pub(crate) fn worth_completing(&self, edit: &BufferEdit) -> bool {
        if edit.typed_in.is_none() {
            return false;
        }
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else { return false };
        let Some(text) = typed(&edit.changes) else { return false };
        tracked.servers.iter().any(|attached| {
            self.capabilities
                .get(attached)
                .is_some_and(|caps| completes_after(caps, trigger_of(text)))
        })
    }

    /// Asks, asks again, or closes the list in the window the edit was made in.
    pub(crate) fn maybe_ask_for_completion(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) {
        let Some(mut window) = edit.window.and_then(|window_id| ctx.window_by_id_mut(window_id))
        else {
            return;
        };
        let opens = self.worth_completing(edit);
        if !opens && open_list(window.read_only()).is_none() {
            return;
        }
        if window.active_buffer_id() != Some(edit.buffer_id) {
            return;
        }
        // An edit that took the cursor out of the name closes the list instead of asking.
        let in_a_name =
            name_at_cursor(window.read_only()).is_some_and(|(_, name)| !name.is_empty());
        if opens || in_a_name {
            // A refresh can mount too: one server's answer may have emptied the list before
            // another's arrives with rows for it.
            let anchor = edit.typed_in;
            // Narrowing a list asks as a name character does, whatever the edit was.
            let trigger = typed(&edit.changes).filter(|_| opens).and_then(trigger_of);
            self.ask_completion(edit.buffer_id, anchor, trigger, &mut window);
        } else {
            self.close_completion(&mut window);
        }
    }

    /// Asks this window's servers what could go where its cursor is. `typed_in` is the mode the
    /// edit was typed in, when the answer may open a list, and `trigger` the trigger character
    /// that asked, if one did.
    pub(crate) fn ask_completion(
        &mut self,
        buffer_id: BufferId,
        typed_in: Option<ModeId>,
        trigger: Option<&str>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) {
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else { return };
        // A key since that moved the editor out of the typed mode would take the list down anyway.
        let anchor = typed_in.and_then(|mode| {
            ctx.focused_widget().typed::<Editor>().filter(|editor| editor.mode() == mode)
        });
        let Some(asked) = Origin::active(ctx.read_only()) else { return };
        let question = Question { anchor, asked, cursor: at.offset };
        let dispatch = ctx.dispatch().clone();
        let window_id = ctx.window_id();
        self.ask_completion_at(&dispatch, window_id, buffer_id, at.position, trigger, question);
    }

    /// Asks every server of `buffer_id` that completes after `trigger` what could go at
    /// `position`. Each answer is its own event, so no server waits on another.
    pub(crate) fn ask_completion_at(
        &mut self,
        dispatch: &DispatchBus,
        window_id: WindowId,
        buffer_id: BufferId,
        position: Position,
        trigger: Option<&str>,
        question: Question,
    ) {
        let Some(tracked) = self.tracked.get(&buffer_id) else { return };
        let params = CompletionParams {
            context: None,
            text_document_position_params: tracked.at(position),
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let resolvers: HashSet<ServerKey> = self
            .capabilities
            .iter()
            .filter(|(_, caps)| caps.completion_resolve)
            .map(|(attached, _)| attached.clone())
            .collect();
        // Asked as the user types, so "nobody here offers that" and "the server has gone" are
        // ordinary rather than worth a toast on each keystroke.
        let _ = self.ask_each::<CompletionRequest>(
            window_id,
            buffer_id,
            |_, caps| completes_after(caps, trigger),
            params,
            |attached, asked_id| {
                let dispatch = dispatch.clone();
                let server = Arc::new(attached.clone());
                let resolves = resolvers.contains(attached);
                Box::new(move |reply| {
                    let items: Arc<[Item]> = match reply {
                        Ok(result) => items_of(result, &server, resolves).into(),
                        // Logged, not toasted: a failing server would say so on every keystroke.
                        Err(failure) => {
                            tracing::debug!(server = %server.name, "no completions: {failure}");
                            Arc::new([])
                        }
                    };
                    tracing::debug!(server = %server.name, "{} completions offered", items.len());
                    dispatch.dispatch_event_in::<CompletionResolved>(
                        window_id,
                        ResolvedCompletion { server, asked_id, question, items },
                    );
                })
            },
        );
    }

    /// Puts one server's answer in its window's list, mounting the list if none is up.
    pub(crate) fn on_completion_resolved(
        &mut self,
        resolved: &ResolvedCompletion,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let question = resolved.question;
        if !self.take_answer(ctx.window_id(), Feature::Completion, resolved.asked_id) {
            return Ok(());
        }
        // Ignore an answer about text or a cursor that has since moved.
        let Some((cursor, prefix)) = name_at_cursor(ctx.read_only()) else {
            return Ok(());
        };
        if Origin::active(ctx.read_only()) != Some(question.asked) || cursor != question.cursor {
            return Ok(());
        }
        let start = cursor.saturating_sub(prefix.chars().count());
        let order = self
            .tracked
            .get(&question.asked.buffer_id)
            .and_then(|tracked| tracked.servers.iter().position(|it| *it == *resolved.server))
            .unwrap_or(usize::MAX);
        let bucket = panel::Bucket {
            server: Arc::clone(&resolved.server),
            order,
            items: Arc::clone(&resolved.items),
            asked: question.asked,
        };
        let open = open_list(ctx.read_only());
        let Some(landing) = landing(open, question.anchor, bucket, start, &prefix) else {
            return Ok(());
        };
        match landing {
            // A list left with no rows removes itself as it settles, leaving the other servers'
            // questions out.
            Landing::Refresh(list, bucket) => {
                ctx.reach(list, move |list| list.show(bucket, start, &prefix));
            }
            // Core drops the mount if the editor has left the mode it was typing in.
            Landing::Mount(anchor, list) => panel::mount(ctx, anchor, *list),
        }
        Ok(())
    }

    /// Takes this window's list down and withdraws its outstanding question.
    pub(crate) fn close_completion(&mut self, ctx: &mut CtxMut<'_, InWindow>) {
        let window_id = ctx.window_id();
        self.supersede(Feature::Completion, window_id);
        self.withdraw_docs(window_id);
        if let Some(list) = open_list(ctx.read_only()) {
            ctx.remove_widget(list);
        }
    }

    pub(crate) fn accept_completion(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let chosen = ctx
            .read_all::<panel::CompletionPanel>()
            .next()
            .and_then(|(_, list)| list.chosen().map(|(item, asked)| (item.clone(), asked)));
        let Some((item, asked)) = chosen else {
            return Ok(());
        };
        // Read before the list closes: the typed letters are what the item replaces.
        let typed = name_at_cursor(ctx.read_only()).map_or_else(String::new, |(_, it)| it);
        self.close_completion(ctx);
        let accepted = Origin::active(ctx.read_only());
        let name_start = self.insert_completion(&item, asked, &typed, ctx)?;
        // The name goes in now; what the server left out follows when it answers, so nothing
        // typed meanwhile is lost.
        if let (Some(resolve), Some(accepted), Some(name_start)) =
            (imports_left_out(&item), accepted, name_start)
        {
            self.resolve_imports(&item.server, resolve, accepted, name_start, ctx);
        }
        Ok(())
    }

    /// Asks the chosen item's server for its documentation, taking back the window's last ask.
    pub(crate) fn on_completion_docs_wanted(
        &mut self,
        wanted: &WantedDocs,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        self.withdraw_docs(window_id);
        let dispatch = ctx.dispatch().clone();
        let key = wanted.key.clone();
        let id = self.servers.next_request_id();
        self.in_flight_documentation.insert(window_id, (ServerKey::clone(&key.server), id));
        self.servers.request::<CompletionResolveRequest>(
            &wanted.key.server,
            id,
            &wanted.item,
            Box::new(move |answer| {
                let documentation = match answer {
                    Ok(result) => decode::read::<CompletionItem>(result)
                        .and_then(|resolved| documentation_of(&resolved.documentation?)),
                    // Taken back for another item; this one is asked again if chosen again.
                    Err(RequestFailed::Cancelled) => return,
                    Err(failure) => {
                        tracing::debug!(server = %key.server.name, "no documentation: {failure}");
                        None
                    }
                };
                let resolved = ResolvedDocs { asked_id: id, key, documentation };
                dispatch.dispatch_event_in::<CompletionDocsResolved>(window_id, resolved);
            }),
        );
        Ok(())
    }

    /// Hands a server's answer about an item's documentation to the list, if it is still up.
    pub(crate) fn on_completion_docs_resolved(
        &mut self,
        resolved: &ResolvedDocs,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Only the window's latest question: an older answer may be about another name's list.
        let answered = self.in_flight_documentation.get(&window_id).map(|(_, id)| *id);
        if answered != Some(resolved.asked_id) {
            return Ok(());
        }
        self.in_flight_documentation.remove(&window_id);
        let Some(list) = open_list(ctx.read_only()) else { return Ok(()) };
        let (key, documentation) = (resolved.key.clone(), resolved.documentation.clone());
        ctx.reach(list, move |list| list.document(key, documentation));
        Ok(())
    }

    /// Takes back `window_id`'s question about an item's documentation, if one is out.
    pub(crate) fn withdraw_docs(&mut self, window_id: WindowId) {
        if let Some((server, id)) = self.in_flight_documentation.remove(&window_id) {
            self.servers.cancel(&server, id);
        }
    }

    /// Asks `server` for the extra edits an item it offered, `resolve`, left out.
    fn resolve_imports(
        &mut self,
        server: &ServerKey,
        resolve: Arc<CompletionItem>,
        accepted: Origin,
        name_start: Position,
        ctx: &mut CtxMut<'_, InWindow>,
    ) {
        let window_id = ctx.window_id();
        let dispatch = ctx.dispatch().clone();
        let server_name = server.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request::<CompletionResolveRequest>(
            server,
            id,
            &resolve,
            Box::new(move |answer| {
                let result = match answer {
                    Ok(result) => result,
                    // The name is in; only what the server would have added is missing.
                    Err(failure) => {
                        tracing::warn!(server = %server_name, "completion item not resolved: {failure}");
                        return;
                    }
                };
                match extra_edits_of(result) {
                    Ok(edits) if edits.is_empty() => {}
                    Ok(edits) => {
                        dispatch.dispatch_event_in::<CompletionImportsResolved>(window_id, ResolvedImports {
                            accepted,
                            name_start,
                            edits,
                        })
                    }
                    Err(reason) => dispatch.dispatch_event::<UserNotification>(
                        Notification::error(format!("Could not add the completion's import: {reason}")),
                    ),
                }
            }),
        );
    }

    /// Applies the extra edits the server sent for an accepted item, as their own undo step.
    pub(crate) fn on_completion_imports_resolved(
        &mut self,
        resolved: &ResolvedImports,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some(now) = Origin::active(ctx.read_only()) else { return Ok(()) };
        if !now.same_document(resolved.accepted) {
            return Ok(());
        }
        if self.edited_elsewhere(resolved.accepted, ctx.window_id()) {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(
                "Could not add the completion's import: The file was edited while it was fetched"
                    .to_string(),
            ));
            return Ok(());
        }
        let edits = landing_before(&resolved.edits, resolved.name_start);
        if edits.is_empty() {
            return Ok(());
        }
        ctx.dispatch_action_here::<apply::ApplyEdits>(apply::ApplyEditsArgs {
            origin: now,
            edits: serde_json::to_string(&edits)?,
            snippet: false,
            as_is: false,
        });
        Ok(())
    }

    /// Applies the item's edit and its additional edits in one transaction. Returns where the
    /// name starts, or `None` when nothing was inserted.
    fn insert_completion(
        &mut self,
        item: &Item,
        asked: Origin,
        typed: &str,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<Option<Position>> {
        let window_id = ctx.window_id();
        let Some(now) = Origin::active(ctx.read_only()) else { return Ok(None) };
        if !now.same_document(asked) || !self.tracked.contains_key(&now.buffer_id) {
            return Ok(None);
        }
        if self.edited_elsewhere(asked, window_id) {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(
                "Could not insert the completion: The file was edited while the list was open"
                    .to_string(),
            ));
            return Ok(None);
        }
        let Some(at) = self.selected(now.buffer_id, ctx.read_only()) else { return Ok(None) };
        let Some(buffer_arc) = ctx.buffers().get(now.buffer_id) else { return Ok(None) };
        let (name, indent, indentation) = {
            let buffer = buffer_arc.read();
            let text = buffer.rope().slice(..);
            let start = at.offset.saturating_sub(typed.chars().count());
            let line_start = text.line_to_char(text.char_to_line(at.offset));
            let indent: String = text
                .slice(line_start..at.offset)
                .chars()
                .take_while(|ch| matches!(ch, ' ' | '\t'))
                .collect();
            let indentation = buffer.indentation(&ctx.config().editor);
            (Range { start: char_to_position(text, start), end: at.position }, indent, indentation)
        };
        let edits = edits_for(item, name, now == asked, &indent, indentation);
        let name_start = edits.last().map(|edit| edit.range.start);
        // One transaction through the editor, so it is undone as one.
        ctx.dispatch_action_here::<apply::ApplyEdits>(apply::ApplyEditsArgs {
            origin: now,
            edits: serde_json::to_string(&edits)?,
            snippet: item.snippet,
            as_is: item.indenting == Indenting::AsIs,
        });
        Ok(name_start)
    }

    /// Records who made `edit`, for [`Self::edited_elsewhere`].
    pub(crate) fn note_author(&mut self, edit: &BufferEdit) {
        self.edited_by.entry(edit.buffer_id).or_default().insert(edit.window, edit.version);
    }

    /// Whether anything but `window_id`'s own editing changed the buffer since `asked`. The
    /// item's positions only survive this window's typing, which happens at the cursor.
    fn edited_elsewhere(&self, asked: Origin, window_id: WindowId) -> bool {
        self.edited_by.get(&asked.buffer_id).is_some_and(|authors| {
            authors
                .iter()
                .any(|(author, version)| *author != Some(window_id) && *version > asked.epoch)
        })
    }

    pub(crate) fn cancel_completion(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        self.close_completion(ctx);
        Ok(())
    }
}

/// Where the window's cursor is, and the name being typed at it as far back as it goes.
fn name_at_cursor(ctx: Ctx<'_, InWindow>) -> Option<(usize, String)> {
    let buffer_arc = ctx.buffers().get(ctx.active_buffer_id()?)?;
    let selection = ctx.read_main::<Editor>()?.document().selection();
    let buffer = buffer_arc.read();
    let text = buffer.rope().slice(..);
    let cursor = selection.primary().cursor(text);
    // Only the line, and only back to its start: a name does not span one.
    let line = text.char_to_line(cursor);
    let start = text.line_to_char(line);
    Some((cursor, typed_prefix(&text.slice(start..cursor).to_string())))
}

/// The list the window has up, if it has one.
fn open_list(ctx: Ctx<'_, InWindow>) -> Option<Handle<panel::CompletionPanel>> {
    ctx.read_all::<panel::CompletionPanel>().next().map(|(handle, _)| handle)
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::events::BufferEdit;
    use keydo_core::buffer::events::BufferOpened;
    use keydo_core::indent::IndentWidth;
    use keydo_core::indent::TabWidth;
    use keydo_core::plugin::deps::ratatui::style::Color;
    use keydo_core::plugin::deps::ratatui::style::Style;
    use keydo_core::selection::Selection;
    use keydo_core::theme::TERMINAL;
    use keydo_core::theme::Theme;
    use keydo_core::theme::ui;
    use keydo_core::transaction::Transaction;
    use keydo_core::tui::popup::PopupFrame;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::window::WindowOpened;
    use keydo_types::BufferId;
    use ropey::Rope;
    use serde_json::json;

    use super::*;
    use crate::servers::OnAnswer;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::tests;

    const WINDOW: WindowId = WindowId::new(3);
    const OTHER_WINDOW: WindowId = WindowId::new(2);
    const BUFFER: BufferId = BufferId::new(1);

    const SPACES: Indentation = Indentation::spaces(IndentWidth::new(4).expect("1 to 16"));

    fn completing_server() -> crate::servers::status::ServerKey {
        crate::servers::status::ServerKey {
            name: "rust-analyzer".into(),
            root: std::path::PathBuf::from("/work"),
        }
    }

    /// The same server as it is shared by the items it offers.
    fn offering_server() -> Arc<ServerKey> {
        Arc::new(completing_server())
    }

    /// A plugin that tracks one buffer against one server that offers completion.
    fn plugin_completing(buffer_id: BufferId) -> LspPlugin {
        let attached = completing_server();
        let mut plugin = LspPlugin::default();
        let path = std::path::PathBuf::from("/work/a.rs");
        plugin.tracked.insert(
            buffer_id,
            crate::TrackedBuffer {
                uri: crate::wire::uri::from_path(&path),
                path,
                language_id: "rust".into(),
                servers: vec![attached.clone()],
            },
        );
        plugin
            .capabilities
            .insert(attached, Capabilities { completion: true, ..Capabilities::default() });
        plugin
    }

    /// One inserted character in window 3, typed in insert or written some other way.
    fn one_character(buffer_id: BufferId, typed: bool) -> BufferEdit {
        let typed_in = typed.then(|| ModeId::new("test.insert"));
        let start = Rope::from_str("let tot\n");
        let txn = Transaction::change(&start, [(7, 7, Some("a".into()))].into_iter());
        BufferEdit::new(buffer_id, txn.changes().clone(), 1, Some(WINDOW), typed_in)
    }

    /// `edit` as made by `window` and producing `version`.
    fn authored(window: Option<WindowId>, version: u64) -> BufferEdit {
        let edit = one_character(BUFFER, false);
        BufferEdit::new(edit.buffer_id, edit.changes, version, window, None)
    }

    #[test]
    fn only_another_authors_edit_since_the_list_was_asked_for_counts_as_elsewhere() {
        let mut plugin = plugin_completing(BUFFER);
        let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 4 };
        plugin.note_author(&authored(Some(OTHER_WINDOW), 4));
        plugin.note_author(&authored(None, 3));
        plugin.note_author(&authored(Some(WINDOW), 6));
        assert!(!plugin.edited_elsewhere(asked, WINDOW), "its own typing, and others' from before");

        plugin.note_author(&authored(None, 7));
        assert!(plugin.edited_elsewhere(asked, WINDOW), "a server edit since");
        assert!(
            !plugin.edited_elsewhere(Origin { buffer_id: BufferId::new(2), ..asked }, WINDOW),
            "another buffer's edits say nothing about this one"
        );

        let mut plugin = plugin_completing(BUFFER);
        plugin.note_author(&authored(Some(OTHER_WINDOW), 5));
        assert!(plugin.edited_elsewhere(asked, WINDOW), "another window's edit since");
    }

    #[test]
    fn a_character_the_user_typed_opens_a_list() {
        let buffer_id = BUFFER;
        let plugin = plugin_completing(buffer_id);
        assert!(plugin.worth_completing(&one_character(buffer_id, true)));
    }

    #[test]
    fn a_character_an_action_inserted_does_not() {
        let buffer_id = BUFFER;
        let plugin = plugin_completing(buffer_id);
        assert!(
            !plugin.worth_completing(&one_character(buffer_id, false)),
            "helix `r`, a paste and an undo all have this shape"
        );
    }

    fn at(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    fn range(start: Position, end: Position) -> Range {
        Range { start, end }
    }

    /// `println` offered for `pri` on line 3, with a `use` on line 0 to go with it.
    fn println_item() -> Item {
        Item {
            server: offering_server(),
            label: "println".into(),
            filter: "println".into(),
            detail: None,
            kind: None,
            label_detail: None,
            range: Some(range(at(3, 4), at(3, 7))),
            text: "println".into(),
            snippet: false,
            additional: vec![
                TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use io;\n".into() },
                TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() },
            ],
            edits_left_out: false,
            indenting: Indenting::AsIs,
            documentation: None,
            resolve: None,
            preselect: false,
        }
    }

    #[test]
    fn a_fresh_item_goes_where_the_server_said_with_everything_it_brings() {
        let edits = edits_for(&println_item(), range(at(3, 4), at(3, 7)), true, "", SPACES);

        assert_eq!(edits.len(), 3);
        assert_eq!(edits[2].range, range(at(3, 4), at(3, 7)));
    }

    #[test]
    fn an_item_the_buffer_has_moved_past_replaces_the_name_as_typed_now() {
        // `prin` typed since the answer: the server's 4..7 would leave the `n` behind.
        let edits = edits_for(&println_item(), range(at(3, 4), at(3, 8)), false, "", SPACES);

        let texts: Vec<&str> = edits.iter().map(|edit| edit.new_text.as_str()).collect();
        assert_eq!(texts, ["use io;\n", "println"], "an edit after the name may have moved");
        assert_eq!(edits[1].range, range(at(3, 4), at(3, 8)));
    }

    #[test]
    fn a_stale_item_that_starts_before_the_name_still_replaces_from_there() {
        // A postfix `x.match` item covers `x.` as well as the typed `ma`.
        let item = Item { range: Some(range(at(3, 0), at(3, 4))), ..println_item() };

        let edits = edits_for(&item, range(at(3, 2), at(3, 5)), false, "", SPACES);

        assert_eq!(edits.last().expect("the item").range, range(at(3, 0), at(3, 5)));
        assert_eq!(edits.len(), 2, "the `use` above survives, the edit after the name does not");
    }

    #[test]
    fn items_are_adjusted_unless_the_server_says_as_is() {
        let result = json!([
            { "label": "plain" },
            { "label": "adjusted", "insertTextMode": 2 },
            { "label": "as is", "insertTextMode": 1 },
        ]);
        let adjusts: Vec<(String, bool)> = items_of(result, &offering_server(), false)
            .into_iter()
            .map(|item| (item.label, item.indenting == Indenting::Adjusted))
            .collect();
        assert_eq!(
            adjusts,
            [("adjusted".into(), true), ("as is".into(), false), ("plain".into(), true)]
        );
    }

    #[test]
    fn an_item_asking_to_adjust_indentation_takes_the_lines_indentation() {
        let text = "match x {\n    _ => {}\n}".to_string();
        let adjusted =
            Item { text: text.clone(), indenting: Indenting::Adjusted, ..println_item() };
        let as_is = Item { text: text.clone(), ..println_item() };

        let new_text = |item: &Item| {
            edits_for(item, range(at(3, 4), at(3, 7)), true, "\t  ", SPACES).pop().unwrap().new_text
        };
        assert_eq!(new_text(&adjusted), "match x {\n\t      _ => {}\n\t  }");
        let tabs = Indentation::tabs(TabWidth::new(4).unwrap());
        let tabbed = edits_for(&adjusted, range(at(3, 4), at(3, 7)), true, "\t", tabs);
        assert_eq!(
            tabbed.last().unwrap().new_text,
            "match x {\n\t\t_ => {}\n\t}",
            "its own indentation in the buffer's style"
        );
        assert_eq!(new_text(&as_is), text, "as is when the server says so");
    }

    #[test]
    fn an_item_with_no_range_replaces_the_name() {
        let item = Item { range: None, ..println_item() };

        assert_eq!(
            edits_for(&item, range(at(3, 4), at(3, 7)), true, "", SPACES)[2].range.start,
            at(3, 4)
        );
    }

    #[test]
    fn a_new_answer_keeps_the_row_that_was_chosen() {
        let items = labelled(&["print", "println", "prinln"]);
        let chosen = |label: &str| Item { label: label.into(), ..println_item() };
        let elsewhere = Item { server: Arc::new(crate::tests::key("other")), ..chosen("println") };

        assert_eq!(reselect(&items, Some(&chosen("println"))), 1);
        assert_eq!(reselect(&items, Some(&chosen("gone"))), 0, "the top once it is not offered");
        assert_eq!(reselect(&items, Some(&elsewhere)), 0, "another server's row of that name");
        assert_eq!(reselect(&items, None), 0);
    }

    #[test]
    fn the_list_lives_as_long_as_the_name_under_the_cursor() {
        let rope = Rope::from_str("let total = 1;\n");
        let text = rope.slice(..);
        // `total` runs 4..9.
        assert!(cursor_still_in_name(text, 4, 9), "at the end of the name");
        assert!(cursor_still_in_name(text, 4, 6), "part way through it");
        assert!(cursor_still_in_name(text, 4, 4), "at its start");
        assert!(!cursor_still_in_name(text, 4, 3), "moved before it");
        assert!(!cursor_still_in_name(text, 4, 10), "moved past the space after it");
        assert!(!cursor_still_in_name(text, 4, 999), "past the end of the buffer");
    }

    #[test]
    fn an_item_says_what_it_is_and_what_to_type() {
        let result = json!([{
            "label": "push",
            "kind": 2,
            "detail": "fn(&mut self, value: T)",
            "insertText": "push",
        }]);

        let items = items_of(result, &offering_server(), false);

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "push");
        assert_eq!(items[0].text, "push");
        assert_eq!(items[0].detail.as_deref(), Some("fn(&mut self, value: T)"));
    }

    #[test]
    fn an_items_documentation_is_read_as_plain_or_markup() {
        let result = json!([
            { "label": "push", "documentation": "Appends.", "additionalTextEdits": [] },
            {
                "label": "pop",
                "documentation": { "kind": "markdown", "value": "Removes the last." },
                "additionalTextEdits": [],
            },
        ]);

        let items = items_of(result, &offering_server(), true);

        let documentation = |label: &str| {
            let item = items.iter().find(|item| item.label == label).expect("offered");
            item.documentation.clone()
        };
        assert_eq!(documentation("push").as_deref(), Some("Appends\\."), "escaped as markdown");
        assert_eq!(documentation("pop").as_deref(), Some("Removes the last."));
        assert!(items.iter().all(|item| item.resolve.is_none()), "nothing left to ask for");
    }

    #[test]
    fn an_item_whose_extra_edits_are_null_has_them_resolved_on_accept() {
        let result = json!([{ "label": "HashMap", "additionalTextEdits": null }]);

        let items = items_of(result, &offering_server(), true);

        assert!(imports_left_out(&items[0]).is_some());
    }

    #[test]
    fn an_item_without_documentation_is_kept_to_ask_for_it() {
        let result = json!([{ "label": "push", "additionalTextEdits": [] }]);

        let items = items_of(result.clone(), &offering_server(), true);

        assert!(items[0].resolve.is_some(), "its documentation is left to ask for");
        assert!(items_of(result, &offering_server(), false)[0].resolve.is_none());
    }

    #[test]
    fn an_item_with_an_unreadable_extra_edit_is_not_offered() {
        let good = json!({
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
            "newText": "use std::io;\n",
        });
        let result = json!([
            { "label": "stdin", "additionalTextEdits": [good.clone(), { "range": 7 }] },
            { "label": "stdout", "additionalTextEdits": [good] },
        ]);

        let labels: Vec<String> = items_of(result, &offering_server(), false)
            .into_iter()
            .map(|item| item.label)
            .collect();

        assert_eq!(labels, ["stdout"]);
    }

    /// A list and a bare array are the same thing to a reader.
    #[test]
    fn a_completion_list_is_read_like_an_array() {
        let result = json!({ "isIncomplete": true, "items": [{ "label": "one" }] });

        assert_eq!(items_of(result, &offering_server(), false)[0].label, "one");
    }

    /// The range is what makes a completion replace the half-typed word rather than land next
    /// to it.
    #[test]
    fn a_text_edit_says_what_it_replaces() {
        let result = json!([{
            "label": "println!",
            "textEdit": {
                "range": {
                    "start": { "line": 3, "character": 4 },
                    "end": { "line": 3, "character": 7 },
                },
                "newText": "println!",
            },
        }]);

        let range = items_of(result, &offering_server(), false)[0].range.expect("a range");

        assert_eq!((range.start.character, range.end.character), (4, 7));
    }

    #[test]
    fn the_edits_that_come_with_it_are_kept() {
        let result = json!([{
            "label": "HashMap",
            "additionalTextEdits": [{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 0 },
                },
                "newText": "use std::collections::HashMap;\n",
            }],
        }]);

        let item = &items_of(result, &offering_server(), false)[0];

        assert_eq!(item.additional.len(), 1);
        assert!(item.additional[0].new_text.contains("HashMap"));
    }

    #[test]
    fn a_snippet_is_kept_whole_for_the_editor_to_fill_in() {
        let result = json!([{
            "label": "map",
            "insertText": "map(|${1:x}| $0)",
            "insertTextFormat": 2,
        }]);

        let item = &items_of(result, &offering_server(), false)[0];

        assert_eq!(item.text, "map(|${1:x}| $0)");
        assert!(item.snippet);
    }

    /// Only a snippet is read as one. A plain item containing a dollar is text.
    #[test]
    fn plain_text_is_not_read_as_a_snippet() {
        let result = json!([{ "label": "price", "insertText": "$total", "insertTextFormat": 1 }]);

        assert_eq!(items_of(result, &offering_server(), false)[0].text, "$total");
    }

    #[test]
    fn an_item_with_nothing_to_show_is_not_offered() {
        let result = json!([{ "label": "  " }, { "kind": 1 }, { "label": "real" }]);

        let labels: Vec<String> =
            items_of(result, &offering_server(), false).into_iter().map(|i| i.label).collect();

        assert_eq!(labels, ["real"]);
    }

    /// An item as a server sent it, with nothing but its label.
    fn sent(label: &str) -> CompletionItem {
        CompletionItem { label: label.into(), ..CompletionItem::default() }
    }

    fn labelled(labels: &[&str]) -> Vec<Item> {
        labels
            .iter()
            .map(|label| Item {
                server: offering_server(),
                label: (*label).into(),
                filter: (*label).into(),
                detail: None,
                kind: None,
                label_detail: None,
                range: None,
                text: (*label).into(),
                snippet: false,
                additional: Vec::new(),
                edits_left_out: false,
                indenting: Indenting::AsIs,
                documentation: None,
                resolve: None,
                preselect: false,
            })
            .collect()
    }

    /// The labels of `items` that `typed` matches, best first, as one server's list ranks them.
    fn matched(items: &[Item], typed: &str) -> Vec<String> {
        let mut ranked = matching(items, typed);
        ranked.sort_by_key(|&(fit, index)| fit.rank(0, index));
        ranked.into_iter().map(|(_, index)| items[index].label.clone()).collect()
    }

    /// rust-analyzer answers `config.` with every member; the typed letters must narrow it.
    #[test]
    fn the_letters_typed_since_narrow_the_list() {
        let items = labelled(&["name", "count", "describe", "into"]);

        assert_eq!(matched(&items, "de"), ["describe"]);
    }

    #[test]
    fn a_prefix_beats_a_match_further_in() {
        let items = labelled(&["undo", "download"]);

        assert_eq!(matched(&items, "do"), ["download", "undo"]);
    }

    #[test]
    fn the_servers_pick_goes_above_what_matches_as_well() {
        let mut items = labelled(&["lock", "log"]);
        items[1].preselect = true;

        assert_eq!(matched(&items, "lo"), ["log", "lock"]);
    }

    #[test]
    fn with_nothing_typed_the_servers_order_stands() {
        let items = labelled(&["BTreeMap", "Bound", "HashMap"]);

        assert_eq!(matched(&items, ""), ["BTreeMap", "Bound", "HashMap"]);
    }

    #[test]
    fn of_equal_matches_the_shorter_comes_first() {
        let items = labelled(&["sort_by_cached_key", "sort_by", "sort"]);

        assert_eq!(matched(&items, "sor"), ["sort", "sort_by", "sort_by_cached_key"]);
    }

    /// rust-analyzer picks `split_off` for `numbers.`, and `it` is typed reaching for `iter`.
    #[test]
    fn a_pick_stays_below_what_matches_the_letters_better() {
        let mut items = labelled(&["split_off", "iter"]);
        items[0].preselect = true;

        assert_eq!(matched(&items, "it"), ["iter", "split_off"]);
    }

    /// `beta` barely matches `a`, and a pick is no reason to show it above real matches.
    #[test]
    fn a_pick_that_barely_matches_stays_below_what_matches_well() {
        let mut items = labelled(&["beta", "alpha"]);
        items[0].preselect = true;

        assert_eq!(matched(&items, "a"), ["alpha", "beta"]);
    }

    /// rust-analyzer ranks by `sortText`, and the order it sends items in is not that.
    #[test]
    fn a_servers_items_are_in_its_sort_text_order() {
        let result = json!([
            { "label": "zebra", "sortText": "1" },
            { "label": "apple", "sortText": "3" },
            { "label": "mango", "sortText": "2" },
            { "label": "banana" },
        ]);

        let labels: Vec<String> =
            items_of(result, &offering_server(), false).into_iter().map(|i| i.label).collect();

        assert_eq!(labels, ["zebra", "mango", "apple", "banana"], "no sortText sorts by label");
    }

    #[test]
    fn a_preselected_item_says_so() {
        let result = json!([{ "label": "log", "preselect": true }, { "label": "lock" }]);

        let items = items_of(result, &offering_server(), false);

        assert!(items.iter().find(|i| i.label == "log").expect("offered").preselect);
        assert!(!items.iter().find(|i| i.label == "lock").expect("offered").preselect);
    }

    /// Letters in order, not all together: what lets `snp` reach `set_name_prefix`.
    #[test]
    fn scattered_letters_still_reach_a_name() {
        assert_eq!(matched(&labelled(&["set_name_prefix", "other"]), "snp"), ["set_name_prefix"]);
    }

    #[test]
    fn matching_ignores_case() {
        assert_eq!(matched(&labelled(&["HashMap"]), "hash").len(), 1);
        assert_eq!(matched(&labelled(&["hashmap"]), "HASH").len(), 1);
    }

    /// The server's order is its ranking, kept for everything the typing does not separate.
    #[test]
    fn items_the_typing_does_not_separate_keep_the_servers_order() {
        assert_eq!(
            matched(&labelled(&["alpha", "beta", "gamma"]), "a"),
            ["alpha", "beta", "gamma"],
            "all match; none of them by prefix except the first"
        );
    }

    #[test]
    fn nothing_typed_is_the_whole_list() {
        assert_eq!(matched(&labelled(&["a", "b"]), "").len(), 2);
    }

    /// A server that wants something matched differently from how it is shown says so, and
    /// `into(as Into)` is meant to be reached by typing `into`.
    #[test]
    fn a_server_can_say_what_to_match_against() {
        let result = json!([{ "label": "into(as Into)", "filterText": "into" }]);

        let items = items_of(result, &offering_server(), false);

        assert_eq!(matched(&items, "int"), ["into(as Into)"]);
    }

    #[test]
    fn the_typed_letters_are_the_name_being_written() {
        assert_eq!(typed_prefix("    config.desc"), "desc");
        assert_eq!(typed_prefix("    config."), "");
        assert_eq!(typed_prefix("let x = foo_bar"), "foo_bar");
        assert_eq!(typed_prefix(""), "");
    }

    #[test]
    fn nothing_to_offer_is_not_an_error() {
        assert!(items_of(Value::Null, &offering_server(), false).is_empty());
        assert!(items_of(json!([]), &offering_server(), false).is_empty());
        assert!(
            items_of(json!({ "isIncomplete": false, "items": [] }), &offering_server(), false)
                .is_empty()
        );
    }

    #[test]
    fn an_item_that_left_its_extra_edits_out_is_resolved_by_the_server_that_sent_it() {
        let server = offering_server();
        let offered = json!({ "label": "HashMap", "data": { "imports": ["std::collections"] } });
        let result = json!([offered.clone(), { "label": "Vec", "additionalTextEdits": [] }]);

        let items = items_of(result, &server, true);

        assert_eq!(items[0].server, server, "resolved by the server that sent it");
        let sent_back = imports_left_out(&items[0]).map(|item| json!(*item));
        assert_eq!(sent_back, Some(offered), "sent back as it came");
        assert_eq!(imports_left_out(&items[1]), None, "it sent its extra edits, even if none");
    }

    #[test]
    fn nothing_is_resolved_from_a_server_that_did_not_say_it_resolves() {
        let result = json!([{ "label": "HashMap", "data": { "imports": [] } }]);

        assert_eq!(items_of(result, &offering_server(), false)[0].resolve, None);
    }

    #[test]
    fn a_resolve_answer_brings_the_extra_edits_the_server_filled_in() {
        let answer = json!({
            "label": "HashMap",
            "additionalTextEdits": [{
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                "newText": "use std::collections::HashMap;\n",
            }],
        });

        let edits = extra_edits_of(answer).expect("readable");

        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].new_text, "use std::collections::HashMap;\n");
        assert_eq!(extra_edits_of(json!({ "label": "Vec" })), Ok(Vec::new()), "none to add");
    }

    #[test]
    fn a_resolve_answer_with_an_unreadable_extra_edit_is_refused() {
        let answer = json!({ "label": "HashMap", "additionalTextEdits": [{ "newText": "x" }] });

        assert!(extra_edits_of(answer).is_err());
    }

    #[test]
    fn only_extra_edits_ending_before_the_name_land_after_it_went_in() {
        let above = TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use a;\n".into() };
        let touching = TextEdit { range: range(at(3, 0), at(3, 4)), new_text: "b".into() };
        let after = TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() };

        let kept = landing_before(&[above.clone(), touching.clone(), after], at(3, 4));

        assert_eq!(kept, [above, touching], "up to and including the name's start");
    }

    /// A server that only says where to put it, without text, means the label.
    #[test]
    fn an_item_with_no_insert_text_types_its_label() {
        let result = json!([{ "label": "value" }]);

        assert_eq!(items_of(result, &offering_server(), false)[0].text, "value");
    }

    /// A list of `labels` from the stage's server, none of them documented, open over the editor.
    fn listing(serving: &mut Serving, labels: &[&str]) {
        listing_from(serving, 0, labels);
    }

    /// As [`listing`], for the name starting at `start`.
    fn listing_from(serving: &mut Serving, start: usize, labels: &[&str]) {
        let server = Arc::new(serving.server.clone());
        let items: Vec<Item> = labels
            .iter()
            .map(|label| Item {
                server: Arc::clone(&server),
                label: (*label).into(),
                filter: (*label).into(),
                detail: None,
                kind: None,
                label_detail: None,
                range: None,
                text: (*label).into(),
                snippet: false,
                additional: Vec::new(),
                edits_left_out: false,
                indenting: Indenting::AsIs,
                documentation: None,
                resolve: Some(Arc::new(sent(label))),
                preselect: false,
            })
            .collect();
        let asked = serving.stage.read_only(Origin::active).unwrap();
        let bucket = panel::Bucket { server, order: 0, items: items.into(), asked };
        serving.stage.handle(|ctx| {
            let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
            panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, start, ""));
        });
        serving.pump();
    }

    /// The column `needle` is drawn from on `row`.
    fn column(row: &str, needle: &str) -> Option<usize> {
        row.find(needle).map(|at| row[..at].chars().count())
    }

    #[tokio::test]
    async fn the_list_lines_its_labels_up_under_the_name_being_completed() {
        let text = "fn main() {\n    let x = f(val\n}\n";
        let start = text.find("val").expect("the name");
        let mut serving = Serving::new(text);
        serving.stage.act::<Editor, _>(|editor, _| {
            editor.set_selection(Selection::point(start + 3));
        });
        listing_from(&mut serving, start, &["value", "valid"]);

        let rows = serving.stage.draw();

        let line = rows.iter().position(|row| row.contains("f(val")).expect("the line");
        let first = line + 1 + usize::from(PopupFrame::BORDER);
        let name = column(&rows[line], "val").expect("the name");
        assert_eq!(column(&rows[first], "value"), Some(name), "below the line");
        assert_eq!(column(&rows[first + 1], "valid"), Some(name));
    }

    #[tokio::test]
    async fn the_list_is_filled_with_the_menus_color() {
        let [popup, menu] = [Color::Rgb(1, 0, 0), Color::Rgb(2, 0, 0)];
        let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
            catalogs.catalog_mut().set(
                Theme::new(TERMINAL)
                    .with([(ui::POPUP, Style::new().bg(popup)), (ui::MENU, Style::new().bg(menu))]),
            );
        });
        listing_from(&mut serving, 0, &["value", "valid"]);

        let (cells, _) = serving.stage.draw_cells();

        let filled = |color| cells.content.iter().filter(|cell| cell.bg == color).count();
        assert!(filled(menu) > 0, "the list is drawn");
        assert_eq!(filled(popup), 0, "and nothing shows beside it");
    }

    #[tokio::test]
    async fn typing_more_of_the_name_leaves_the_list_where_it_is() {
        let text = "fn main() {\n    let x = f(val\n}\n";
        let start = text.find("val").expect("the name");
        let mut serving = Serving::new(text);
        serving.stage.act::<Editor, _>(|editor, _| {
            editor.set_selection(Selection::point(start + 3));
        });
        listing_from(&mut serving, start, &["value"]);
        let before = serving.stage.draw();

        serving.stage.type_text("u");
        let after = serving.stage.draw();

        let line = after.iter().position(|row| row.contains("f(valu")).expect("the line");
        let first = line + 1 + usize::from(PopupFrame::BORDER);
        assert_eq!(column(&after[first], "value"), column(&before[first], "value"));
        assert_eq!(column(&after[first], "value"), column(&after[line], "valu"));
    }

    /// Moves the open list's choice by `by` rows, and hands the plugin what that fired.
    fn choose(serving: &mut Serving, by: isize) {
        let list = serving.stage.read_only(open_list).expect("a list");
        serving.stage.act_on(list, |list, _| list.step(by));
        serving.pump();
    }

    /// The resolve requests and cancels sent, as the items asked about and the ids taken back.
    fn traffic(serving: &mut Serving) -> (Vec<(String, OnAnswer)>, Vec<i64>) {
        let (mut asked, mut cancelled) = (Vec::new(), Vec::new());
        for outbound in tests::sent(&mut serving.received) {
            match outbound {
                Outbound::Request { method, params, reply, .. }
                    if method == "completionItem/resolve" =>
                {
                    asked.push((params["label"].as_str().expect("a label").to_string(), reply));
                }
                Outbound::Cancel { id } => cancelled.push(id),
                _ => {}
            }
        }
        (asked, cancelled)
    }

    fn shown(serving: &mut Serving) -> Option<String> {
        serving.stage.read_only(|ctx| {
            let (_, list) = ctx.read_all::<panel::CompletionPanel>().next()?;
            list.documentation().map(str::to_string)
        })
    }

    #[tokio::test]
    async fn accepting_a_snippet_hands_the_editor_its_text_as_a_snippet() {
        let mut serving = Serving::new("fn main() {}\n");
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let item = Item {
            snippet: true,
            text: "push(${1:value})".into(),
            resolve: None,
            ..labelled(&["push"]).remove(0)
        };
        let item = Item { server: Arc::new(serving.server.clone()), ..item };
        let asked = serving.stage.read_only(Origin::active).unwrap();
        let bucket = panel::Bucket {
            server: Arc::clone(&item.server),
            order: 0,
            items: vec![item].into(),
            asked,
        };
        serving.stage.handle(|ctx| {
            let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
            panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, 0, ""));
        });

        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| plugin.accept_completion(&(), ctx)).expect("accepted");

        let snippets: Vec<bool> = serving
            .actions()
            .iter()
            .filter_map(|invocation| invocation.params_of::<apply::ApplyEdits>())
            .map(|args| args.snippet)
            .collect();
        assert_eq!(snippets, [true]);
    }

    #[tokio::test]
    async fn neither_an_old_completion_nor_its_deferred_import_edits_a_new_path() {
        let mut serving = Serving::new("fn main() {}\n");
        let id = serving.buffer_id();
        serving.deliver::<BufferOpened>(id);
        serving.deliver::<WindowOpened>(());
        listing(&mut serving, &["push"]);
        assert!(serving.stage.read_only(open_list).is_some());
        let asked = serving.stage.read_only(Origin::active).unwrap();
        let item = labelled(&["push"]).remove(0);
        let import = ResolvedImports {
            accepted: asked,
            name_start: at(0, 0),
            edits: vec![TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use a;\n".into() }],
        };
        serving.save_as("new.rs");
        assert!(serving.stage.read_only(open_list).is_none());

        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| {
            assert!(plugin.insert_completion(&item, asked, "", ctx).unwrap().is_none());
            plugin.on_completion_imports_resolved(&import, ctx).unwrap();
        });
        assert!(serving.actions().is_empty());
    }

    #[tokio::test]
    async fn the_chosen_item_is_asked_about_and_its_answer_shown_beside_the_list() {
        let mut serving = Serving::new("fn main() {}\n");
        listing(&mut serving, &["push", "peek"]);

        let (mut asked, _) = traffic(&mut serving);
        let (label, reply) = asked.pop().expect("a question");
        assert_eq!(label, "push", "the first row");
        let documentation = json!({ "kind": "markdown", "value": "Appends." });
        reply(Ok(json!({ "label": "push", "documentation": documentation })));
        serving.pump();

        assert_eq!(shown(&mut serving).as_deref(), Some("Appends."));
    }

    /// A list of `labels`, each documented with `documentation`, with its documentation widget.
    fn documented_listing(serving: &mut Serving, labels: &[&str], documentation: &str) {
        let server = Arc::new(serving.server.clone());
        let items: Vec<Item> = labels
            .iter()
            .map(|label| Item {
                server: Arc::clone(&server),
                label: (*label).into(),
                filter: (*label).into(),
                detail: None,
                kind: None,
                label_detail: None,
                range: None,
                text: (*label).into(),
                snippet: false,
                additional: Vec::new(),
                edits_left_out: false,
                indenting: Indenting::AsIs,
                documentation: Some(documentation.into()),
                resolve: None,
                preselect: false,
            })
            .collect();
        let asked = serving.stage.read_only(Origin::active).unwrap();
        let bucket = panel::Bucket { server, order: 0, items: items.into(), asked };
        serving.stage.handle(|ctx| {
            let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
            panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, 0, ""));
        });
        serving.pump();
    }

    /// Runs the list's action that scrolls its documentation down.
    fn scroll_docs_down(serving: &mut Serving) {
        let list = serving.stage.read_only(open_list).expect("a list");
        let scrolled =
            serving.stage.act_on(list, |list, ctx| list.scroll_documentation_down(&(), ctx));
        assert!(scrolled.is_ok());
    }

    #[tokio::test]
    async fn the_documentation_comes_down_with_its_list() {
        let mut serving = Serving::new("fn main() {}\n");
        documented_listing(&mut serving, &["push"], "Appends.");
        let docs = |serving: &Serving| {
            serving.stage.read_only(|ctx| ctx.read_all::<panel::CompletionDocs>().count())
        };
        assert_eq!(docs(&serving), 1, "mounted with the list");

        let list = serving.stage.read_only(open_list).expect("a list");
        serving.stage.handle(|ctx| ctx.remove_widget(list));

        assert_eq!(docs(&serving), 0);
    }

    #[tokio::test]
    async fn the_chosen_items_documentation_is_drawn_beside_the_list() {
        let mut serving = Serving::new("fn main() {}\n");
        documented_listing(&mut serving, &["push"], "Appends.");

        let rows = serving.stage.draw();

        let label = rows.iter().position(|row| row.contains("push")).expect("the list");
        let docs = column(&rows[label], "Appends.").expect("on the list's first row");
        assert!(docs > column(&rows[label], "push").expect("the label"), "to its right");
    }

    #[tokio::test]
    async fn the_documentation_scrolls_and_starts_another_item_from_the_top() {
        let lines: Vec<String> = (0..40).map(|n| format!("line {n}")).collect();
        let mut serving = Serving::new("fn main() {}\n");
        documented_listing(&mut serving, &["push", "peek"], &lines.join("\n\n"));
        let top =
            |serving: &mut Serving| serving.stage.draw().iter().any(|row| row.contains("line 0"));
        assert!(top(&mut serving));

        scroll_docs_down(&mut serving);
        assert!(!top(&mut serving), "scrolled past its first line");

        choose(&mut serving, 1);
        assert!(top(&mut serving), "the next item's from the top");
    }

    #[tokio::test]
    async fn choosing_another_item_takes_back_the_question_and_coming_back_asks_again() {
        let mut serving = Serving::new("fn main() {}\n");
        listing(&mut serving, &["push", "peek"]);
        let (first, _) = traffic(&mut serving);

        choose(&mut serving, 1);
        let (second, cancelled) = traffic(&mut serving);
        assert_eq!(cancelled.len(), 1, "the first question taken back");
        assert_eq!(second.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["peek"]);
        for (_, reply) in first {
            reply(Err(RequestFailed::Cancelled));
        }
        serving.pump();
        choose(&mut serving, -1);

        let (third, _) = traffic(&mut serving);
        assert_eq!(third.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["push"]);
    }

    #[test]
    fn documentation_is_kept_apart_for_items_that_share_a_label() {
        let overloads: Vec<Item> = ["fn(i32)", "fn(&str)"]
            .into_iter()
            .map(|detail| Item {
                detail: Some(detail.into()),
                resolve: Some(Arc::new(CompletionItem {
                    detail: Some(detail.into()),
                    ..sent("new")
                })),
                ..labelled(&["new"]).remove(0)
            })
            .collect();
        let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 0 };
        let bucket =
            panel::Bucket { server: offering_server(), order: 0, items: overloads.into(), asked };
        let mut list = panel::CompletionPanel::new(bucket, 0, "");
        let (key, _) = list.take_question().expect("asked");

        list.document(key, Some("From a number.".into()));
        list.step(1);

        assert_eq!(list.documentation(), None);
        assert!(list.take_question().is_some(), "the other overload is asked about");
    }

    #[tokio::test]
    async fn closing_the_list_takes_back_the_question_about_its_item() {
        let mut serving = Serving::new("fn main() {}\n");
        listing(&mut serving, &["push"]);
        let (_, _) = traffic(&mut serving);
        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| plugin.close_completion(ctx));

        let (_, cancelled) = traffic(&mut serving);
        assert_eq!(cancelled.len(), 1);
    }

    #[tokio::test]
    async fn an_answer_to_a_question_taken_back_is_not_shown() {
        let mut serving = Serving::new("fn main() {}\n");
        listing(&mut serving, &["push", "peek"]);
        let (mut first, _) = traffic(&mut serving);
        choose(&mut serving, 1);
        let _second = traffic(&mut serving);

        let (_, reply) = first.pop().expect("the first question");
        reply(Ok(json!({ "label": "push", "documentation": "Appends." })));
        serving.pump();
        choose(&mut serving, -1);

        assert_eq!(shown(&mut serving), None, "push's answer came after it was taken back");
    }
}

/// The floating list the items are shown in, and the documentation drawn beside it.
pub mod panel {
    use std::collections::HashMap;
    use std::sync::Arc;

    use gen_lsp_types::CompletionItem;
    use keydo_core::action::WidgetActionOutcome;
    use keydo_core::attachment::Lifetime;
    use keydo_core::context::Ctx;
    use keydo_core::context::CtxMut;
    use keydo_core::context::InWindow;
    use keydo_core::context::Of;
    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Position;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::layout::Size;
    use keydo_core::plugin::deps::ratatui::style::Style;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::text::Span;
    use keydo_core::plugin::deps::ratatui::widgets::Widget;
    use keydo_core::theme::ui;
    use keydo_core::tui::markdown::FenceHighlighter;
    use keydo_core::tui::markdown::Header;
    use keydo_core::tui::popup::MarkdownPanel;
    use keydo_core::tui::popup::PopupFrame;
    use keydo_core::tui::popup::Scroll;
    use keydo_core::tui::popup::ScrollDirection;
    use keydo_core::tui::popup::Side;
    use keydo_core::tui::popup::beside;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Focus;
    use keydo_core::tui::widget::Focusable;
    use keydo_core::tui::widget::RenderOnly;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::window::handle::ActiveHandle;
    use keydo_core::window::handle::Handle;
    use unicode_segmentation::UnicodeSegmentation;

    use super::CompletionDocsWanted;
    use super::CompletionList;
    use super::Item;
    use super::ItemKey;
    use super::WantedDocs;
    use super::kind_name;
    use super::matched_chars;
    use super::matching;
    use super::reselect;
    use super::still_completing;
    use crate::apply::Origin;
    use crate::servers::status::ServerKey;
    use crate::ui::panel::COMPLETION_Z;

    /// The widest a label and its detail are drawn before they are cut short.
    const LABEL_MAX_WIDTH: usize = 32;
    /// Between a label and its kind.
    const KIND_GAP: usize = 2;
    /// The narrowest documentation worth drawing beside the list.
    const DOC_MIN_WIDTH: u16 = 30;
    /// A comfortable measure for prose.
    const DOC_MAX_WIDTH: u16 = 72;
    /// Rows of documentation drawn before it scrolls.
    const DOC_MAX_ROWS: u16 = 12;
    /// Enough to choose from without covering the code being written.
    const MAX_ROWS: usize = 10;

    /// The offers for the name being typed, and which one is chosen.
    pub struct CompletionPanel {
        /// Each server's latest offers for the name at `start`, in configured server order.
        buckets: Vec<Bucket>,
        /// What the buckets offer for the name as typed, best first, each as its bucket and its
        /// index there.
        rows: Vec<(usize, usize)>,
        selected: usize,
        /// Where the name being completed starts; the list closes once the cursor leaves it.
        start: usize,
        /// What servers answered for the documentation of this name's items.
        documented: HashMap<ItemKey, Option<String>>,
        /// The item whose documentation is being asked for.
        asking: Option<ItemKey>,
        /// The name as typed, whose letters are marked in the labels.
        typed: String,
        /// How wide the widest label and the widest kind among the rows are.
        columns: (usize, usize),
        /// The documentation drawn beside it.
        docs: Option<Handle<CompletionDocs>>,
    }

    /// The chosen offer's documentation, drawn beside its list.
    pub struct CompletionDocs {
        scroll: Scroll,
        /// The item the scroll is for; another one starts from the top.
        scrolled: Option<ItemKey>,
    }

    /// One server's latest offers.
    pub(crate) struct Bucket {
        pub server: Arc<ServerKey>,
        /// The server's place in the file's configured order. Its matches rank above a later
        /// server's, weak matches and the servers' picks aside.
        pub order: usize,
        /// Everything it offered, before the typing narrows it.
        pub items: Arc<[Item]>,
        /// What the items were measured against.
        pub asked: Origin,
    }

    impl CompletionPanel {
        /// A list of `bucket`'s offers for the name at `start`, narrowed to `typed`.
        pub(crate) fn new(bucket: Bucket, start: usize, typed: &str) -> Self {
            let mut list = Self {
                buckets: Vec::new(),
                rows: Vec::new(),
                selected: 0,
                start,
                documented: HashMap::new(),
                asking: None,
                typed: String::new(),
                columns: (0, 0),
                docs: None,
            };
            list.show(bucket, start, typed);
            list
        }

        /// Replaces `bucket.server`'s offers with `bucket`, asked about the name at `start`,
        /// and narrows every server's to `typed`. Offers about another name are dropped.
        pub(crate) fn show(&mut self, bucket: Bucket, start: usize, typed: &str) {
            // Held by its own answer, so the selection outlives its bucket being replaced. More
            // of the name typed chooses the best match again.
            let previous = self
                .rows
                .get(self.selected)
                .filter(|_| typed == self.typed)
                .map(|&(bucket, index)| (Arc::clone(&self.buckets[bucket].items), index));
            if start != self.start {
                self.buckets.clear();
                self.documented.clear();
                self.asking = None;
                self.start = start;
            }
            self.buckets.retain(|kept| kept.server != bucket.server);
            if !bucket.items.is_empty() {
                let at = self.buckets.partition_point(|kept| kept.order <= bucket.order);
                self.buckets.insert(at, bucket);
            }
            // The buckets are in configured order, so a bucket's place is its server's; the
            // server's own ranking breaks ties.
            let mut ranked: Vec<_> = self
                .buckets
                .iter()
                .enumerate()
                .flat_map(|(at, bucket)| {
                    matching(&bucket.items, typed).into_iter().map(move |(fit, i)| (fit, (at, i)))
                })
                .collect();
            ranked.sort_by_key(|&(fit, (at, index))| fit.rank(at, index));
            self.rows = ranked.into_iter().map(|(_, row)| row).collect();
            // The very row while its answer stands; its server and label once that is replaced.
            let exact = previous.as_ref().and_then(|(items, index)| {
                self.rows.iter().position(|&(bucket, at)| {
                    at == *index && Arc::ptr_eq(&self.buckets[bucket].items, items)
                })
            });
            let previous = previous.as_ref().map(|(items, index)| &items[*index]);
            self.selected = exact
                .unwrap_or_else(|| reselect(self.rows.iter().map(|&row| self.item(row)), previous));
            self.typed = typed.to_string();
            self.columns = self.rows.iter().fold((0, 0), |(label, kind), &row| {
                let item = self.item(row);
                let kind_width = item.kind.and_then(kind_name).map_or(0, str::len);
                let label_width = labelled(item, LABEL_MAX_WIDTH).iter().map(Span::width).sum();
                (label.max(label_width), kind.max(kind_width))
            });
        }

        fn item(&self, (bucket, index): (usize, usize)) -> &Item {
            &self.buckets[bucket].items[index]
        }

        /// The chosen item's documentation, as it came or as its server sent it on request.
        pub(crate) fn documentation(&self) -> Option<&str> {
            let (item, _) = self.chosen()?;
            if let Some(documentation) = &item.documentation {
                return Some(documentation);
            }
            self.documented.get(&item.key())?.as_deref()
        }

        /// Keeps what a server answered for the documentation of the item `key`.
        pub(crate) fn document(&mut self, key: ItemKey, documentation: Option<String>) {
            if self.asking.as_ref() == Some(&key) {
                self.asking = None;
            }
            self.documented.insert(key, documentation);
        }

        /// Marks the chosen item asked about and returns it, unless it is answered or being asked.
        pub(crate) fn take_question(&mut self) -> Option<(ItemKey, Arc<CompletionItem>)> {
            let (item, _) = self.chosen()?;
            if item.documentation.is_some() {
                return None;
            }
            let sent = Arc::clone(item.resolve.as_ref()?);
            let key = item.key();
            if self.documented.contains_key(&key) || self.asking.as_ref() == Some(&key) {
                return None;
            }
            self.asking = Some(key.clone());
            Some((key, sent))
        }

        /// Whether nothing offered matches the name as typed.
        pub(crate) fn is_empty(&self) -> bool {
            self.rows.is_empty()
        }

        /// The chosen item, and what its server measured it against.
        pub(crate) fn chosen(&self) -> Option<(&Item, Origin)> {
            let &(bucket, index) = self.rows.get(self.selected)?;
            let bucket = &self.buckets[bucket];
            Some((&bucket.items[index], bucket.asked))
        }

        pub(crate) fn select_next(
            &mut self,
            _: &(),
            _: &mut CtxMut<'_, Of<Self>>,
        ) -> anyhow::Result<WidgetActionOutcome<Self>> {
            self.step(1);
            Ok(WidgetActionOutcome::done())
        }

        pub(crate) fn select_prev(
            &mut self,
            _: &(),
            _: &mut CtxMut<'_, Of<Self>>,
        ) -> anyhow::Result<WidgetActionOutcome<Self>> {
            self.step(-1);
            Ok(WidgetActionOutcome::done())
        }

        /// Moves the selection, wrapping at either end.
        pub(crate) fn step(&mut self, by: isize) {
            let len = self.rows.len() as isize;
            if len > 0 {
                self.selected = (self.selected as isize + by).rem_euclid(len) as usize;
            }
        }

        pub(crate) fn scroll_documentation_down(
            &mut self,
            _: &(),
            ctx: &mut CtxMut<'_, Of<Self>>,
        ) -> anyhow::Result<WidgetActionOutcome<Self>> {
            scroll_documentation(self.docs, ScrollDirection::Down, ctx);
            Ok(WidgetActionOutcome::done())
        }

        pub(crate) fn scroll_documentation_up(
            &mut self,
            _: &(),
            ctx: &mut CtxMut<'_, Of<Self>>,
        ) -> anyhow::Result<WidgetActionOutcome<Self>> {
            scroll_documentation(self.docs, ScrollDirection::Up, ctx);
            Ok(WidgetActionOutcome::done())
        }

        /// The rows `visible` holds, scrolled so the selection stays in view, and its index there.
        fn window(&self, visible: usize) -> (Vec<&Item>, usize) {
            let rows = visible.min(MAX_ROWS).min(self.rows.len());
            let selected = self.selected.min(self.rows.len().saturating_sub(1));
            let first = selected.saturating_sub(rows.saturating_sub(1));
            let shown = self.rows[first..first + rows].iter().map(|&row| self.item(row)).collect();
            (shown, selected - first)
        }

        fn height(&self, main: Rect) -> u16 {
            let rows = MAX_ROWS.min(self.rows.len()) as u16;
            if rows == 0 {
                return 0;
            }
            (rows + PopupFrame::CHROME.height).min(main.height)
        }

        /// As wide as the widest row, so the list is no wider than what it offers.
        fn width(&self) -> u16 {
            let (label, kind) = self.columns;
            let kind = if kind > 0 { KIND_GAP + kind } else { 0 };
            u16::try_from(label + kind).unwrap_or(u16::MAX) + PopupFrame::CHROME.width
        }

        /// `show` given the chosen item's signature over its documentation, when it has either.
        fn with_docs<R>(
            &self,
            language: Option<&str>,
            show: impl FnOnce(&MarkdownPanel) -> R,
        ) -> Option<R> {
            let (item, _) = self.chosen()?;
            let signature = signature(item);
            // A server that gives no signature writes it at the top of the documentation.
            let header = signature
                .as_deref()
                .map_or(Header::OpeningFences, |code| Header::Code { code, language });
            let docs = MarkdownPanel::new(header, self.documentation().unwrap_or_default());
            (!docs.is_empty()).then(|| show(&docs))
        }

        /// Where its host drew the start of the name being completed.
        fn name_cell(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Position> {
            let host = ctx.host()?.typed::<Editor>()?;
            let editor = ctx.read(host.handle())?;
            let area = ctx.area_of(host.handle())?;
            editor.document().laid(area, Some(host.mode()), ctx.in_window()).cell_of(self.start)
        }

        /// Under the name's line within `main`, clear of `avoid`, with its labels under the name.
        fn list_area(
            &self,
            main: Rect,
            avoid: impl IntoIterator<Item = Rect>,
            cursor: Option<Position>,
            name: Option<Position>,
        ) -> Rect {
            let at = labels_at(name, cursor, main);
            let size = Size { width: self.width(), height: self.height(main) };
            beside(main, avoid, at, size, Side::Below)
        }

        /// Where the chosen item's documentation goes beside the list drawn in `list`, if it has
        /// any and there is room.
        fn documentation_beside(
            &self,
            main: Rect,
            cursor: Option<Position>,
            list: Rect,
            language: Option<&str>,
        ) -> Option<Rect> {
            if list.height == 0 {
                return None;
            }
            let below = cursor.is_some_and(|cursor| list.y > cursor.y);
            self.with_docs(language, |docs| documentation_area(main, list, below, docs))?
        }
    }

    /// Mounts `list` over `editor` while the editor stays focused in the mode it is in, with its
    /// documentation attached to it.
    pub(crate) fn mount(
        ctx: &mut CtxMut<'_, InWindow>,
        editor: ActiveHandle<Editor>,
        list: CompletionPanel,
    ) {
        let lifetime = Lifetime::WhileFocusedInMode;
        let list =
            ctx.attach_floating_focus::<CompletionList, _>(editor, list, COMPLETION_Z, lifetime);
        let docs = CompletionDocs { scroll: Scroll::default(), scrolled: None };
        let docs =
            ctx.attach_floating_render_only(list, docs, COMPLETION_Z, Lifetime::UntilDetached);
        ctx.reach(list.handle(), move |list| list.docs = Some(docs));
    }

    /// Asks `docs` to move half the height it is shown at.
    fn scroll_documentation(
        docs: Option<Handle<CompletionDocs>>,
        direction: ScrollDirection,
        ctx: &mut CtxMut<'_, Of<CompletionPanel>>,
    ) {
        if let Some(docs) = docs {
            ctx.reach(docs, move |docs| docs.scroll.ask(direction));
        }
    }

    impl CompletionDocs {
        /// The list it is attached to, and the language of the editor that list completes in.
        fn list<'a>(
            ctx: Ctx<'a, Of<Self>>,
        ) -> Option<(Handle<CompletionPanel>, &'a CompletionPanel, Option<String>)> {
            let handle = ctx.host()?.typed::<CompletionPanel>()?.handle();
            let list = ctx.read(handle)?;
            let editor = ctx.host_of(handle).and_then(|editor| editor.typed::<Editor>());
            let language = editor.and_then(|editor| ctx.read(editor.handle()));
            Some((handle, list, language.and_then(Editor::language_name)))
        }
    }

    /// The cell the list's labels start in: under the name, below the cursor's row if it wrapped.
    fn labels_at(
        name: Option<Position>,
        cursor: Option<Position>,
        bounds: Rect,
    ) -> Option<Position> {
        let at = match name {
            Some(name) => {
                Position { y: cursor.map_or(name.y, |cursor| cursor.y.max(name.y)), ..name }
            }
            None => cursor?,
        };
        Some(PopupFrame::origin_for_text_at(at, bounds))
    }

    /// Beside `list` on the side that holds `docs`, else the roomier, and as tall as they need.
    fn documentation_area(
        main: Rect,
        list: Rect,
        below: bool,
        docs: &MarkdownPanel,
    ) -> Option<Rect> {
        let wanted = docs.wanted_width().clamp(DOC_MIN_WIDTH, DOC_MAX_WIDTH);
        let right = main.right().saturating_sub(list.right());
        let left = list.x.saturating_sub(main.x);
        let on_right = right >= wanted || (left < wanted && right >= left);
        let room = if on_right { right } else { left };
        if room < DOC_MIN_WIDTH {
            return None;
        }
        let width = wanted.min(room);
        let x = if on_right { list.right() } else { list.x - width };
        let tall =
            if below { main.bottom().saturating_sub(list.y) } else { list.bottom() - main.y };
        let height = docs.height(width, tall.min(DOC_MAX_ROWS + PopupFrame::CHROME.height));
        if height == 0 {
            return None;
        }
        let y = if below { list.y } else { list.bottom() - height };
        Some(Rect { x, y, width, height })
    }

    /// The signature shown over an item's documentation, unless it says no more than the label.
    fn signature(item: &Item) -> Option<String> {
        let detail = item.detail.as_deref()?.trim();
        let name = item.label.split(['(', '<', ' ']).next().unwrap_or(&item.label);
        (!detail.is_empty() && detail.split('<').next() != Some(name)).then(|| detail.to_string())
    }

    /// An item's label and, after it, its label detail, cut to `width` columns, the detail first.
    fn labelled(item: &Item, width: usize) -> Vec<Span<'static>> {
        let label = cut(&item.label, width);
        let room = width.saturating_sub(Line::raw(label.as_str()).width() + 1);
        let detail = item.label_detail.as_deref().filter(|_| room >= 2);
        let mut spans = vec![Span::raw(label)];
        if let Some(detail) = detail {
            spans.push(Span::raw(format!(" {}", cut(detail, room))));
        }
        spans
    }

    /// `label`, cut to `width` columns with a `…`.
    fn cut(label: &str, width: usize) -> String {
        if Line::raw(label).width() <= width {
            return label.to_string();
        }
        let mut cut = String::new();
        let mut used = 0;
        for ch in label.chars() {
            let ch_width = Line::raw(ch.to_string()).width();
            if used + ch_width >= width {
                break;
            }
            cut.push(ch);
            used += ch_width;
        }
        cut.push('…');
        cut
    }

    impl Renderable for CompletionPanel {
        type Mount = Focus;

        /// Asks for the chosen item's documentation; gone once nothing matches or the name is left.
        fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
            if !self.is_empty() && still_completing(ctx.in_window(), self.start) {
                if let Some((key, item)) = self.take_question() {
                    let wanted = WantedDocs { key, item };
                    ctx.dispatch_event_here::<CompletionDocsWanted>(wanted);
                }
                return;
            }
            ctx.remove();
        }

        fn render(&self, list: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
            if self.rows.is_empty() {
                return;
            }
            let theme = ctx.runtime().theme();
            let block = PopupFrame::block(theme).style(theme.surface(ui::MENU));
            let inner = block.inner(list);
            block.render(list, buf);
            let chosen = theme.get(ui::MENU_SELECTED);
            let dim = theme.get(ui::TEXT_MUTED);
            let matched = theme.get(ui::MENU_MATCH);
            let content = PopupFrame::inner(list);
            let (label_width, _) = self.columns;
            let (rows, cursor) = self.window(usize::from(inner.height));
            let first = self.selected.min(self.rows.len().saturating_sub(1)) - cursor;
            for (row, item) in rows.iter().enumerate() {
                let y = inner.y + row as u16;
                // The chosen row's detail and kind stay readable on the selection.
                let quiet = if row == cursor {
                    buf.set_style(Rect { y, height: 1, ..inner }, chosen);
                    Style::new()
                } else {
                    dim
                };
                let marked = matched_chars(&item.label, &self.typed);
                let mut spans = Vec::new();
                for (at, span) in labelled(item, label_width).into_iter().enumerate() {
                    if at > 0 {
                        spans.push(span.style(quiet));
                        continue;
                    }
                    spans.extend(span.content.graphemes(true).enumerate().map(|(at, grapheme)| {
                        let hit = u32::try_from(at).is_ok_and(|at| marked.contains(&at));
                        Span::styled(grapheme.to_string(), if hit { matched } else { Style::new() })
                    }));
                }
                if let Some(kind) = item.kind.and_then(kind_name) {
                    let drawn: usize = spans.iter().map(Span::width).sum();
                    spans.push(Span::raw(" ".repeat(label_width.saturating_sub(drawn) + KIND_GAP)));
                    spans.push(Span::styled(kind, quiet));
                }
                Line::from(spans).render(Rect { y, height: 1, ..content }, buf);
            }
            let total = u16::try_from(self.rows.len()).unwrap_or(u16::MAX);
            let first = u16::try_from(first).unwrap_or(u16::MAX);
            PopupFrame::scrollbar(list, buf, theme, total, first);
        }
    }

    /// Attached to the editor: its keys arrive as actions bound in its mode, never as raw input.
    impl Focusable for CompletionPanel {}

    impl Floatable for CompletionPanel {
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            let beneath = ctx.placed().filter(|placed| placed.floating).map(|placed| placed.area);
            let name = self.name_cell(ctx);
            Some(self.list_area(ctx.main_area(), beneath, ctx.cursor(), name))
        }
    }

    impl Renderable for CompletionDocs {
        type Mount = RenderOnly;

        /// Starts another item's documentation from the top, and settles a scroll asked for.
        fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
            let shown = Self::list(ctx.read_only()).map(|(_, list, language)| {
                let rows = ctx
                    .area()
                    .and_then(|area| list.with_docs(language.as_deref(), |docs| docs.rows(area)));
                (list.chosen().map(|(item, _)| item.key()), rows)
            });
            let (chosen, rows) = shown.unwrap_or_default();
            if chosen != self.scrolled {
                self.scrolled = chosen;
                self.scroll = Scroll::default();
            }
            if self.scroll.is_asked() {
                // Against where the documentation now goes; with none shown, nowhere.
                let (shown, total) = rows.unwrap_or_default();
                self.scroll.settle(shown, total);
            }
        }

        fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
            let Some((_, list, language)) = Self::list(ctx) else { return };
            let theme = ctx.runtime().theme();
            let highlight = FenceHighlighter::new(ctx.runtime().languages(), theme);
            let scroll = Some(&self.scroll);
            list.with_docs(language.as_deref(), |docs| {
                docs.render(area, buf, theme, &highlight, scroll)
            });
        }
    }

    impl Floatable for CompletionDocs {
        /// Beside its list, when the chosen item has documentation and there is room.
        fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            let (handle, list, language) = Self::list(ctx)?;
            let beside = ctx.area_of(handle)?;
            list.documentation_beside(ctx.main_area(), ctx.cursor(), beside, language.as_deref())
        }
    }

    #[cfg(test)]
    mod tests {

        use keydo_snippet::session::Indenting;
        use keydo_types::BufferId;

        use super::*;
        use crate::completion::Landing;
        use crate::completion::landing;

        const BUFFER: BufferId = BufferId::new(1);

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        /// Where the list and the documentation beside it go.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct Layout {
            list: Rect,
            documentation: Option<Rect>,
        }

        impl CompletionPanel {
            /// Where the list goes and, as its documentation widget places it, what is beside it.
            fn lay_out(
                &self,
                main: Rect,
                cursor: Option<Position>,
                name: Option<Position>,
                language: Option<&str>,
            ) -> Layout {
                let list = self.list_area(main, std::iter::empty(), cursor, name);
                let documentation = self.documentation_beside(main, cursor, list, language);
                Layout { list, documentation }
            }
        }

        fn panel_of(count: usize) -> CompletionPanel {
            CompletionPanel::new(bucket(0, items(count), 0), 0, "")
        }

        fn items(count: usize) -> Vec<Item> {
            let labels: Vec<String> = (0..count).map(|n| format!("item{n}")).collect();
            offers(0, &labels.iter().map(String::as_str).collect::<Vec<_>>())
        }

        /// The servers in configured order.
        fn server(order: usize) -> Arc<ServerKey> {
            Arc::new(crate::tests::key(["first", "second"][order]))
        }

        /// What the `order`th server offers, labelled `labels`.
        fn offers(order: usize, labels: &[&str]) -> Vec<Item> {
            labels
                .iter()
                .map(|label| Item {
                    server: server(order),
                    label: (*label).into(),
                    filter: (*label).into(),
                    detail: None,
                    kind: None,
                    label_detail: None,
                    range: None,
                    text: (*label).into(),
                    snippet: false,
                    additional: Vec::new(),
                    edits_left_out: false,
                    indenting: Indenting::AsIs,
                    documentation: None,
                    resolve: None,
                    preselect: false,
                })
                .collect()
        }

        /// The `order`th server's answer, measured against buffer 1 at `epoch`.
        fn bucket(order: usize, items: Vec<Item>, epoch: u64) -> Bucket {
            Bucket {
                server: server(order),
                order,
                items: items.into(),
                asked: Origin { buffer_id: BUFFER, source_generation: 0, epoch },
            }
        }

        /// The rows, as their labels.
        fn rows(panel: &CompletionPanel) -> Vec<&str> {
            panel.rows.iter().map(|&row| panel.item(row).label.as_str()).collect()
        }

        /// A list showing both servers' offers for the name at 4.
        fn both_offering(first: &[&str], second: &[&str], typed: &str) -> CompletionPanel {
            let mut panel = CompletionPanel::new(bucket(0, offers(0, first), 1), 4, typed);
            panel.show(bucket(1, offers(1, second), 1), 4, typed);
            panel
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(panel_of(0).lay_out(full(), None, None, None).list.height, 0);
            assert_eq!(panel_of(0).window(MAX_ROWS).0.len(), 0);
        }

        #[test]
        fn a_long_list_is_capped_at_what_fits() {
            let panel = panel_of(200);

            assert_eq!(
                panel.lay_out(full(), None, None, None).list.height,
                MAX_ROWS as u16 + PopupFrame::CHROME.height
            );
        }

        #[test]
        fn the_visible_rows_follow_the_selection_down_a_long_list() {
            let mut panel = panel_of(50);
            panel.step(12);

            let (rows, cursor) = panel.window(MAX_ROWS);

            assert_eq!(rows.len(), MAX_ROWS);
            assert_eq!(rows[cursor].label, "item12", "the selected row is on screen");
        }

        #[test]
        fn stepping_wraps_at_either_end() {
            let mut panel = panel_of(3);

            panel.step(-1);
            assert_eq!(panel.selected, 2, "up from the top is the bottom");
            panel.step(1);
            assert_eq!(panel.selected, 0, "and down from the bottom is the top");
        }

        #[test]
        fn a_new_answer_keeps_the_chosen_row_where_it_went() {
            let mut panel = panel_of(3);
            panel.step(1);

            // item1 moves to the bottom, so falling back to the top would choose item2.
            let mut reordered = items(3);
            reordered.rotate_right(1);
            panel.show(bucket(0, reordered, 1), 0, "");

            assert_eq!(panel.chosen().expect("a row").0.label, "item1");
        }

        fn signed(label: &str, detail: &str) -> Option<String> {
            signature(&Item { detail: Some(detail.into()), ..offers(0, &[label]).remove(0) })
        }

        #[test]
        fn a_signature_that_only_repeats_the_label_is_left_out() {
            assert_eq!(signed("BTreeSet", "BTreeSet<K, A>"), None);
            assert_eq!(
                signed("len()", "fn(&self) -> usize").as_deref(),
                Some("fn(&self) -> usize")
            );
        }

        #[test]
        fn typing_more_of_the_name_chooses_the_best_match_again() {
            let mut panel =
                CompletionPanel::new(bucket(0, offers(0, &["split", "iter"]), 0), 0, "");
            panel.step(1);

            panel.show(bucket(0, offers(0, &["split", "iter"]), 1), 0, "it");

            assert_eq!(panel.chosen().expect("a row").0.label, "iter");
        }

        #[test]
        fn an_empty_answer_from_one_server_leaves_the_others_offers() {
            let mut panel = both_offering(&["len"], &["length"], "le");

            panel.show(bucket(0, Vec::new(), 2), 4, "le");

            assert_eq!(rows(&panel), ["length"]);
        }

        #[test]
        fn a_later_answer_replaces_only_its_own_servers_offers() {
            let mut panel = both_offering(&["len"], &["length"], "le");

            panel.show(bucket(1, offers(1, &["lens"]), 2), 4, "le");

            assert_eq!(rows(&panel), ["len", "lens"]);
        }

        /// A list of `count` items whose server sends their documentation on request.
        fn undocumented(count: usize) -> CompletionPanel {
            CompletionPanel::new(bucket(0, sent_on_request(count), 0), 0, "")
        }

        fn sent_on_request(count: usize) -> Vec<Item> {
            items(count)
                .into_iter()
                .map(|item| {
                    let sent =
                        CompletionItem { label: item.label.clone(), ..CompletionItem::default() };
                    Item { resolve: Some(Arc::new(sent)), ..item }
                })
                .collect()
        }

        /// The label the list asks about next, if it asks.
        fn asks_about(list: &mut CompletionPanel) -> Option<String> {
            list.take_question().map(|(key, _)| key.label)
        }

        #[test]
        fn an_item_is_asked_about_while_unanswered_and_not_already_being_asked() {
            let mut list = undocumented(3);

            assert_eq!(asks_about(&mut list).as_deref(), Some("item0"));
            assert_eq!(asks_about(&mut list), None, "already being asked");
            list.step(1);
            assert_eq!(asks_about(&mut list).as_deref(), Some("item1"));
            list.step(-1);

            assert_eq!(
                asks_about(&mut list).as_deref(),
                Some("item0"),
                "its question was taken back"
            );
        }

        #[test]
        fn an_item_answered_for_is_not_asked_about_again() {
            let mut list = undocumented(2);
            let (key, _) = list.take_question().expect("asked");
            list.document(key, None);

            assert_eq!(asks_about(&mut list), None, "answered, if with nothing");
        }

        #[test]
        fn an_item_that_came_with_its_documentation_is_not_asked_about() {
            let documented = items(1)
                .into_iter()
                .map(|item| Item { documentation: Some("Doc.".into()), ..item });
            let mut list = CompletionPanel::new(bucket(0, documented.collect(), 0), 0, "");

            assert!(list.take_question().is_none());
            assert_eq!(list.documentation(), Some("Doc."));
        }

        #[test]
        fn documentation_sent_on_request_shows_only_while_its_item_is_chosen() {
            let mut list = undocumented(2);
            let (key, _) = list.take_question().expect("asked");

            list.document(key, Some("Adds things up.".into()));
            assert_eq!(list.documentation(), Some("Adds things up."));
            list.step(1);

            assert_eq!(list.documentation(), None);
        }

        #[test]
        fn documentation_outlives_the_list_being_refilled_for_the_same_name() {
            let mut list = undocumented(2);
            let (key, _) = list.take_question().expect("asked");
            list.document(key, Some("Adds things up.".into()));

            list.show(bucket(0, sent_on_request(2), 1), 0, "item");

            assert_eq!(list.documentation(), Some("Adds things up."));
            assert_eq!(asks_about(&mut list), None);
        }

        /// Two items, the first documented with `documentation`.
        fn documented(documentation: &str) -> CompletionPanel {
            let mut list = undocumented(2);
            let (key, _) = list.take_question().expect("asked");
            list.document(key, Some(documentation.into()));
            list
        }

        /// Where a list documented with `documentation` goes, with no host, from `cursor`.
        fn documented_at(full: Rect, (x, y): (u16, u16), documentation: &str) -> Layout {
            let cursor = Some(Position { x, y });
            documented(documentation).lay_out(full, cursor, None, None)
        }

        #[test]
        fn documentation_goes_right_of_the_list_when_it_fits_there() {
            let placed = documented_at(full(), (10, 5), "Adds things up.");

            assert_eq!(
                placed.list.x,
                10 - PopupFrame::BORDER - PopupFrame::PADDING,
                "its text from the cursor's column"
            );
            let right = placed.list.right();
            assert_eq!(
                placed.documentation,
                Some(Rect::new(right, 6, DOC_MIN_WIDTH, 1 + PopupFrame::CHROME.height))
            );
        }

        #[test]
        fn documentation_goes_left_of_the_list_when_the_right_has_no_room() {
            let placed = documented_at(full(), (100, 5), "Adds things up.");

            assert_eq!(
                placed.list.x,
                100 - PopupFrame::BORDER - PopupFrame::PADDING,
                "the list stays where it is"
            );
            let left = placed.list.x - DOC_MIN_WIDTH;
            assert_eq!(placed.documentation.map(|docs| docs.x), Some(left));
        }

        #[test]
        fn documentation_is_left_out_with_no_room_on_either_side() {
            let list = documented("Adds things up.").width();
            let narrow = Rect { width: list + DOC_MIN_WIDTH - 1, ..full() };

            assert_eq!(documented_at(narrow, (0, 5), "Adds things up.").documentation, None);
        }

        #[test]
        fn documentation_is_as_wide_as_its_longest_line_up_to_the_room_beside_the_list() {
            let line = "x".repeat(70);

            let list = documented(&line).width();
            let roomy = documented_at(full(), (0, 5), &line);
            let cramped = documented_at(Rect { width: list + 50, ..full() }, (0, 5), &line);

            assert_eq!(roomy.documentation.map(|docs| docs.width), Some(72));
            assert_eq!(cramped.documentation.map(|docs| docs.width), Some(50));
        }

        #[test]
        fn documentation_is_taller_than_the_list_up_to_its_most_rows() {
            let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
            let long = format!("```\n{}\n```", lines.join("\n"));

            let placed = documented_at(full(), (0, 5), &long);

            assert_eq!(placed.list.height, 2 + PopupFrame::CHROME.height);
            let shape = placed.documentation.map(|docs| (docs.y, docs.height));
            assert_eq!(shape, Some((6, DOC_MAX_ROWS + PopupFrame::CHROME.height)));
        }

        #[test]
        fn documentation_over_the_line_grows_up_from_the_bottom_of_the_list() {
            let long = (0..20).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

            let placed = documented_at(full(), (0, 37), &long);

            assert_eq!(placed.list.bottom(), 37, "turned over the line near the status line");
            assert_eq!(placed.documentation.map(|docs| docs.bottom()), Some(37));
        }

        fn bounds() -> Rect {
            Rect::new(0, 0, 120, 40)
        }

        #[test]
        fn the_labels_start_under_the_name_inside_the_border_and_padding() {
            let x = 10 - PopupFrame::BORDER - PopupFrame::PADDING;
            let labels =
                labels_at(Some(Position::new(10, 3)), Some(Position::new(14, 3)), bounds());
            assert_eq!(labels, Some(Position::new(x, 3)));
        }

        #[test]
        fn the_labels_go_below_the_row_the_name_wrapped_onto() {
            let x = 70 - PopupFrame::BORDER - PopupFrame::PADDING;
            let labels = labels_at(Some(Position::new(70, 3)), Some(Position::new(2, 4)), bounds());
            assert_eq!(labels, Some(Position::new(x, 4)));
        }

        #[test]
        fn the_labels_follow_the_cursor_with_no_name_drawn() {
            let x = 14 - PopupFrame::BORDER - PopupFrame::PADDING;
            assert_eq!(
                labels_at(None, Some(Position::new(14, 3)), bounds()),
                Some(Position::new(x, 3))
            );
        }

        #[test]
        fn a_name_at_the_left_edge_keeps_the_list_inside_the_window() {
            let bounds = Rect { x: 5, ..bounds() };
            let labels = labels_at(Some(Position::new(5, 3)), Some(Position::new(7, 3)), bounds);
            assert_eq!(labels, Some(Position::new(5, 3)));
        }

        #[test]
        fn the_list_sits_under_the_line_being_typed_without_a_host() {
            let panel = panel_of(3);
            let cursor = Some(Position::new(8, 20));

            let x = 8 - PopupFrame::BORDER - PopupFrame::PADDING;
            assert_eq!(
                panel.lay_out(full(), cursor, None, None).list.as_position(),
                (x, 21).into()
            );
        }

        #[test]
        fn the_chosen_row_stays_in_view_when_the_list_is_cut_short() {
            let mut panel = panel_of(12);
            panel.step(9);

            let (rows, chosen) = panel.window(4);

            assert_eq!(rows.len(), 4);
            assert_eq!(rows[chosen].label, "item9");
        }

        /// After a `.`, what was offered for the word before it is about another name.
        #[test]
        fn offers_about_an_older_name_are_not_shown() {
            let mut panel = CompletionPanel::new(bucket(0, offers(0, &["config"]), 1), 4, "");

            panel.show(bucket(1, offers(1, &["count"]), 2), 11, "");

            assert_eq!(rows(&panel), ["count"]);
        }

        #[test]
        fn a_weak_match_from_the_first_server_sorts_below_the_seconds_good_one() {
            let panel = both_offering(&["helpmean"], &["length"], "len");

            assert_eq!(rows(&panel), ["length", "helpmean"], "len is barely in helpmean");
        }

        /// As in Helix: the first server's matches stay together above the second's, so a list
        /// does not interleave two servers' rankings.
        #[test]
        fn a_good_match_from_the_first_server_sorts_above_a_closer_one_from_the_second() {
            let panel = both_offering(&["filename"], &["len"], "len");

            assert_eq!(rows(&panel), ["filename", "len"]);
        }

        #[test]
        fn matches_as_close_as_each_other_keep_the_configured_server_order() {
            let panel = both_offering(&["load", "lock"], &["log"], "lo");

            assert_eq!(rows(&panel), ["load", "lock", "log"]);
        }

        #[test]
        fn an_empty_first_answer_mounts_nothing_and_a_later_one_with_rows_does() {
            let nothing = landing::<(), ()>(None, Some(()), bucket(0, Vec::new(), 1), 4, "le");
            assert!(nothing.is_none(), "an empty list would still take Enter and Tab");

            let later =
                landing::<(), ()>(None, Some(()), bucket(1, offers(1, &["left"]), 1), 4, "le");

            let Some(Landing::Mount((), list)) = later else { panic!("the second answer mounts") };
            assert_eq!(rows(&list), ["left"]);
        }

        #[test]
        fn an_answer_for_a_list_already_up_refreshes_it_even_when_empty() {
            let refresh = landing::<(), ()>(Some(()), None, bucket(0, Vec::new(), 1), 4, "le");

            assert!(matches!(refresh, Some(Landing::Refresh((), _))));
        }

        #[test]
        fn an_answer_that_may_not_open_a_list_mounts_nothing() {
            let answer = bucket(0, offers(0, &["left"]), 1);

            assert!(landing::<(), ()>(None, None, answer, 4, "le").is_none());
        }

        #[test]
        fn the_selection_stays_on_its_item_when_another_servers_answer_lands() {
            let mut panel =
                CompletionPanel::new(bucket(1, offers(1, &["log", "lock"]), 1), 4, "lo");
            panel.step(1);

            panel.show(bucket(0, offers(0, &["load"]), 1), 4, "lo");

            assert_eq!(rows(&panel), ["load", "log", "lock"], "the first server's row goes first");
            let (chosen, _) = panel.chosen().expect("a row");
            assert_eq!((&chosen.server, chosen.label.as_str()), (&server(1), "lock"));
        }

        #[test]
        fn the_selection_stays_on_its_row_among_rows_of_the_same_name() {
            let mut same_name = offers(1, &["new", "new"]);
            same_name[1].text = "new_in".into();
            let mut panel = CompletionPanel::new(bucket(1, same_name, 1), 0, "");
            panel.step(1);

            panel.show(bucket(0, offers(0, &["next"]), 1), 0, "");

            assert_eq!(panel.chosen().expect("a row").0.text, "new_in");
        }

        #[test]
        fn the_chosen_item_is_measured_against_what_its_own_server_was_asked() {
            let mut panel = CompletionPanel::new(bucket(0, offers(0, &["load"]), 1), 4, "lo");
            panel.show(bucket(1, offers(1, &["log"]), 2), 4, "lo");

            let first = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 1 };
            assert_eq!(panel.chosen().expect("a row").1, first);
            panel.step(1);
            assert_eq!(panel.chosen().expect("a row").1, Origin { epoch: 2, ..first });
        }
    }
}
