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
mod tests;

/// The floating list the items are shown in, and the documentation drawn beside it.
pub mod panel;
