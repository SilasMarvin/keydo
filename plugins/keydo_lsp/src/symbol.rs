//! Symbols: what is in this file, and what is in the project by that name.
//!
//! Two requests with one picker. `textDocument/documentSymbol` answers with everything in one
//! file and is filtered here, because the whole answer is already in hand.
//! `workspace/symbol` answers a *query*, so every keystroke is a new question for the server —
//! nothing is in hand until one is asked, and the picker starts empty.
//!
//! A document answer is a tree: a module holds a struct which holds a field. It is flattened
//! depth first, so a parent is followed by what is inside it and the list reads in the order
//! the file does. The nesting is not shown — a filtered list would carry indentation that
//! meant nothing — but it is what the request asks for, because a server sending the flat
//! shape instead has already thrown the structure away and cannot be asked for it back.

use std::any::Any;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::window::WindowId;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::QueryChangeCallback;
use ropey::RopeSlice;
use serde::Deserialize;
use serde_json::Value;

use crate::picker;
use crate::picker::Located;
use crate::position::Location;
use crate::position::Range;
use crate::position::approximate_column;
use crate::position::column_in;
use crate::uri;

/// A server answered a document symbol request.
pub(crate) struct DocumentSymbolsResolved;

impl KeydoEvent for DocumentSymbolsResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedSymbols;
}

pub(crate) struct ResolvedSymbols {
    pub window_id: WindowId,
    pub symbols: Vec<Symbol>,
}

/// `SymbolKind`, as a number on the wire. Kept as the number so a kind this client has never
/// heard of still renders as something rather than being dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kind(u8);

impl Kind {
    /// The spec's own name for it, short enough for a column.
    fn label(self) -> &'static str {
        match self.0 {
            1 => "file",
            2 => "module",
            3 => "namespace",
            4 => "package",
            5 => "class",
            6 => "method",
            7 => "property",
            8 => "field",
            9 => "constructor",
            10 => "enum",
            11 => "interface",
            12 => "function",
            13 => "variable",
            14 => "constant",
            15 => "string",
            16 => "number",
            17 => "boolean",
            18 => "array",
            19 => "object",
            20 => "key",
            21 => "null",
            22 => "variant",
            23 => "struct",
            24 => "event",
            25 => "operator",
            26 => "type param",
            _ => "",
        }
    }
}

/// One symbol, wherever it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Symbol {
    name: String,
    kind: Kind,
    /// Absolute, because that is what opening it takes.
    path: PathBuf,
    /// 1-based, as the open-file action counts.
    line: usize,
    column: usize,
    /// The path as the row shows it, relative to the workspace root. Empty when every row is
    /// in the file that was asked about and naming it on each one would say nothing.
    shown: String,
}

impl Symbol {
    /// What the right-hand column says: a line number when every row is in the same file, and
    /// a path and line when they are not.
    fn location(&self) -> String {
        if self.shown.is_empty() {
            self.line.to_string()
        } else {
            format!("{}:{}", self.shown, self.line)
        }
    }
}

impl PickerItem for Symbol {
    /// The name, and the file when that is worth searching too.
    fn filter_text(&self) -> String {
        if self.shown.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.shown)
        }
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
            .cell(self.kind.label().to_string())
            .cell(self.name.clone())
            .cell(self.location())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Located for Symbol {
    fn path(&self) -> &Path {
        &self.path
    }

    fn line(&self) -> usize {
        self.line
    }

    fn column(&self) -> usize {
        self.column
    }
}

/// `DocumentSymbol`: the tree shape, which is what a server sends when told the client reads
/// it. `selectionRange` is the name itself; `range` is the whole item, body and all.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireDocumentSymbol {
    name: String,
    #[serde(default)]
    kind: u8,
    selection_range: Range,
    /// Left unread, so that one malformed grandchild costs only itself rather than every
    /// symbol above it.
    #[serde(default)]
    children: Option<Vec<Value>>,
}

/// `SymbolInformation`, and the `WorkspaceSymbol` that replaced it: the flat shape, which
/// names its own file because the answer spans the project.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSymbolInformation {
    name: String,
    #[serde(default)]
    kind: u8,
    location: Location,
}

/// Everything in one file, flattened depth first.
///
/// The answer is `DocumentSymbol[] | SymbolInformation[] | null`. The two are told apart by
/// `location`, which only the flat one has — so an array that yields no tree nodes at all is
/// the flat shape, and an array that yields some is the tree with the rest unreadable.
///
/// `text` is the file the answer is about, which is open and tracked, so every column here is
/// converted rather than approximated.
pub(crate) fn in_document(result: &Value, path: &Path, text: RopeSlice) -> Vec<Symbol> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    let tree = nodes(items);
    if tree.is_empty() {
        return in_workspace(result);
    }
    let mut flat = Vec::new();
    for node in &tree {
        flatten(node, path, text, &mut flat);
    }
    flat
}

/// Every element that reads as a tree node, dropping the ones that do not.
///
/// Per element rather than per array: a server that sends one symbol without a
/// `selectionRange`, or a kind too large for the byte it is read into, would otherwise cost
/// the file's other five hundred and be reported as a file with nothing in it.
fn nodes(items: &[Value]) -> Vec<WireDocumentSymbol> {
    items.iter().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect()
}

fn flatten(node: &WireDocumentSymbol, path: &Path, text: RopeSlice, into: &mut Vec<Symbol>) {
    let start = node.selection_range.start;
    into.push(Symbol {
        name: node.name.clone(),
        kind: Kind(node.kind),
        path: path.to_path_buf(),
        line: start.line + 1,
        column: column_in(text, start),
        // Same file for every row, so the path would be the same noise on each one.
        shown: String::new(),
    });
    for child in nodes(node.children.as_deref().unwrap_or_default()) {
        flatten(&child, path, text, into);
    }
}

/// Everything in the project matching a query, before anything decides how a row reads.
pub(crate) fn in_workspace(result: &Value) -> Vec<Symbol> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let wire: WireSymbolInformation = serde_json::from_value(item.clone()).ok()?;
            let path = uri::to_path(&wire.location.uri)?;
            // A server that answered without a range wants to be asked again before it will
            // say where this is. Nothing resolves symbols here, and a row that cannot be
            // jumped to is worse than no row.
            let start = wire.location.range?.start;
            Some(Symbol {
                name: wire.name,
                kind: Kind(wire.kind),
                path,
                line: start.line + 1,
                column: approximate_column(start),
                shown: String::new(),
            })
        })
        .collect()
}

/// Names every row's file against the workspace root, now that they are all in hand.
pub(crate) fn relative_to(root: &Path, symbols: Vec<Symbol>) -> Vec<Symbol> {
    symbols
        .into_iter()
        .map(|symbol| Symbol {
            shown: symbol.path.strip_prefix(root).unwrap_or(&symbol.path).display().to_string(),
            ..symbol
        })
        .collect()
}

pub(crate) type SymbolsWidget = PickerWidget<NucleoMatcher<Symbol>, Symbol>;

pub(crate) struct SymbolsMode;

register_mode! {
    SymbolsMode {
        const ID: &'static str = "keydo_lsp.symbols";
        const TITLE: &'static str = "Symbols";
        const DESCRIPTION: &'static str = "Pick a symbol to jump to.";
        type Widget = SymbolsWidget;
    }
}

/// Where the open project searches are putting their results, by the batch each one's pane was
/// launched with.
///
/// The query arrives in the picker and the answer arrives on a server's task, and neither can
/// reach the other. A search leaves the injector it wants filled here, and keyed rather than in
/// one slot because the action can be pressed again: a second search must not be handed the
/// first one's answers, nor take the first one's picker away from it.
pub(crate) type Results = Arc<Mutex<HashMap<u64, Search>>>;

/// One open project search.
pub(crate) struct Search {
    /// Which query the injector belongs to. Bumped for every query the picker asks, so an
    /// answer to a query that has since been typed over can be told from a current one.
    generation: u64,
    injector: PickerInjector<Symbol>,
}

/// What the picker asks and the plugin answers.
pub(crate) struct Query {
    pub batch: u64,
    pub generation: u64,
    pub text: String,
}

/// Takes a closed search's slot away with it.
///
/// Held by the query callback, which the picker owns: a picker that is cancelled, chosen from,
/// or whose window goes away leaves no injector behind to be pushed into and no matched set
/// still alive.
struct Registration {
    results: Results,
    batch: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        lock(&self.results).remove(&self.batch);
    }
}

/// A picker that panicked mid-query must not take every later query with it: the worst a
/// poisoned slot holds is one search's injector.
fn lock(results: &Results) -> std::sync::MutexGuard<'_, HashMap<u64, Search>> {
    results.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Which searches still have a picker open.
pub(crate) fn open_searches(results: &Results) -> HashSet<u64> {
    lock(results).keys().copied().collect()
}

/// The injector a `batch`'s search wants `generation`'s answers pushed into, if that is still
/// the query it is showing.
pub(crate) fn injector_for(
    results: &Results,
    batch: u64,
    generation: u64,
) -> Option<PickerInjector<Symbol>> {
    let open = lock(results);
    let search = open.get(&batch)?;
    (search.generation == generation).then(|| search.injector.clone())
}

fn columns(name_width: u16) -> Vec<ColumnSpec> {
    vec![
        ColumnSpec::new("Kind", Constraint::Length(11)),
        ColumnSpec::new("Name", Constraint::Percentage(name_width)),
        // Truncated from the start, so a path too long to fit loses its root rather than the
        // file and line that say which symbol this is.
        ColumnSpec::new("Location", Constraint::Percentage(100 - name_width)).truncate_start(),
    ]
}

/// Mounts the picker over one file's symbols, all of them already in hand.
pub(crate) fn mount_document(ctx: &mut dyn ExecutionContext, symbols: Vec<Symbol>) {
    let config = PickerConfig {
        title: format!("Document Symbols ({})", symbols.len()),
        placeholder: "Filter symbols…".into(),
        columns: columns(60),
        preview: Some(Box::new(picker::file_preview::<Symbol>(&*ctx))),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (SymbolsWidget, _) = PickerWidget::new(config, None, None, dispatch);
    for symbol in symbols {
        injector.push(symbol);
    }
    picker::focus::<SymbolsMode, _, _>(ctx, widget, "symbols");
}

/// Mounts the picker over the project, with nothing in it: there is no answer until there is a
/// question, and the question is whatever gets typed.
pub(crate) fn mount_workspace(ctx: &mut dyn ExecutionContext, batch: u64, results: Results) {
    let config = PickerConfig {
        title: "Workspace Symbols".into(),
        placeholder: "Search the project…".into(),
        columns: columns(45),
        preview: Some(Box::new(picker::file_preview::<Symbol>(&*ctx))),
        // A keystroke is a question for the server, so they are not sent per keystroke.
        debounce_ms: 150,
        recreate_injector_on_query_change: true,
    };

    let dispatch = ctx.dispatch().clone();
    // An event rather than an action, because a query is news and not an instruction to this
    // window: what answers it is the plugin, which is nowhere near here.
    let on_query_change: QueryChangeCallback<Symbol> = Arc::new({
        let dispatch = dispatch.clone();
        let registration = Registration { results, batch };
        move |query, injector| {
            // The picker has just built this injector and cleared the last query's rows off
            // the screen. Recording it with a new generation is what stops the answer to that
            // query, which may still be on its way, arriving under this one.
            let generation = {
                let mut open = lock(&registration.results);
                let generation = open.get(&batch).map_or(1, |search| search.generation + 1);
                open.insert(batch, Search { generation, injector: injector.clone() });
                generation
            };
            // An empty query asks a server for everything it has, which is not a search.
            if query.trim().is_empty() {
                return;
            }
            dispatch.dispatch_event::<WorkspaceSymbolQuery>(Query {
                batch,
                generation,
                text: query.to_string(),
            });
        }
    });

    let (widget, _injector): (SymbolsWidget, _) =
        PickerWidget::new(config, None, Some(on_query_change), dispatch);
    picker::focus::<SymbolsMode, _, _>(ctx, widget, "symbols");
}

// ── Actions ─────────────────────────────────────────────────────────────────

/// The key the user presses for this file's symbols. Asks the server; the picker comes later.
pub struct DocumentSymbols;

impl KeydoAction for DocumentSymbols {
    const ID: &'static str = "keydo_lsp.document_symbols";
    const TITLE: &'static str = "Document Symbols";
    const DESCRIPTION: &'static str = "List what is in this file.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(DocumentSymbols, crate::LspPlugin::document_symbols);

/// Internal: dispatched to the window that asked, once an answer is in hand.
pub(crate) struct OpenDocumentSymbols;

impl KeydoAction for OpenDocumentSymbols {
    const ID: &'static str = "keydo_lsp.open_document_symbols";
    const TITLE: &'static str = "Open Document Symbols";
    const DESCRIPTION: &'static str = "Open the document symbols picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenDocumentSymbols, crate::LspPlugin::open_document_symbols);

/// Internal: run by the floating client, in the window that will hold the picker.
pub(crate) struct ShowDocumentSymbols;

impl KeydoAction for ShowDocumentSymbols {
    const ID: &'static str = "keydo_lsp.show_document_symbols";
    const TITLE: &'static str = "Show Document Symbols";
    const DESCRIPTION: &'static str = "Mount the document symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowDocumentSymbols, crate::LspPlugin::show_document_symbols);

/// The key the user presses to search the project.
///
/// Nothing is asked here. A project search has no answer until there is a query, so this only
/// opens the pane and the typing does the asking.
pub struct WorkspaceSymbols;

impl KeydoAction for WorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.workspace_symbols";
    const TITLE: &'static str = "Workspace Symbols";
    const DESCRIPTION: &'static str = "Search the whole project for a symbol by name.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(WorkspaceSymbols, crate::LspPlugin::workspace_symbols);

/// Internal: run by the floating client, in the window that will hold the picker.
pub(crate) struct ShowWorkspaceSymbols;

impl KeydoAction for ShowWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.show_workspace_symbols";
    const TITLE: &'static str = "Show Workspace Symbols";
    const DESCRIPTION: &'static str = "Mount the workspace symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowWorkspaceSymbols, crate::LspPlugin::show_workspace_symbols);

/// What was typed into an open project search.
pub(crate) struct WorkspaceSymbolQuery;

impl KeydoEvent for WorkspaceSymbolQuery {
    type Scope = keydo_core::event::Global;
    type Payload = Query;
}

pub(crate) fn spawn_document_float(
    ctx: &mut dyn ExecutionContext,
    batch: u64,
) -> PluginActionResult {
    picker::spawn_float(ctx, format!("{} {batch}", ShowDocumentSymbols::ID))
}

pub(crate) fn spawn_workspace_float(
    ctx: &mut dyn ExecutionContext,
    batch: u64,
) -> PluginActionResult {
    picker::spawn_float(ctx, format!("{} {batch}", ShowWorkspaceSymbols::ID))
}

pub(crate) struct OpenSymbolSelection;

impl KeydoAction for OpenSymbolSelection {
    const ID: &'static str = "keydo_lsp.symbols.open";
    const TITLE: &'static str = "Open Symbol";
    const DESCRIPTION: &'static str = "Jump to the selected symbol in the originating window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_widget_action_in!(OpenSymbolSelection, SymbolsMode, picker::open_selected);

pub(crate) struct NextSymbol;

impl KeydoAction for NextSymbol {
    const ID: &'static str = "keydo_lsp.symbols.next";
    const TITLE: &'static str = "Next Symbol";
    const DESCRIPTION: &'static str = "Move selection down.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_widget_action_in!(NextSymbol, SymbolsMode, SymbolsWidget::select_next);

pub(crate) struct PrevSymbol;

impl KeydoAction for PrevSymbol {
    const ID: &'static str = "keydo_lsp.symbols.prev";
    const TITLE: &'static str = "Previous Symbol";
    const DESCRIPTION: &'static str = "Move selection up.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_widget_action_in!(PrevSymbol, SymbolsMode, SymbolsWidget::select_prev);

pub(crate) struct CancelSymbols;

impl KeydoAction for CancelSymbols {
    const ID: &'static str = "keydo_lsp.symbols.cancel";
    const TITLE: &'static str = "Cancel Symbols";
    const DESCRIPTION: &'static str = "Close the picker.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_widget_action_in!(CancelSymbols, SymbolsMode, SymbolsWidget::cancel);

#[cfg(test)]
mod tests {
    use ropey::Rope;
    use serde_json::json;

    use super::*;

    fn range(line: usize, character: usize) -> Value {
        json!({
            "start": { "line": line, "character": character },
            "end": { "line": line, "character": character + 4 },
        })
    }

    /// Twelve wide ASCII lines: enough for every position the tests name, and a column in it
    /// is the column the server counted.
    fn ascii() -> Rope {
        Rope::from_str(&format!("{}\n", "x".repeat(40)).repeat(12))
    }

    /// A module holds a struct holds a field. The list reads the way the file does: a parent,
    /// then what is inside it, then the next parent.
    #[test]
    fn a_tree_is_flattened_into_the_order_the_file_reads_in() {
        let result = json!([
            {
                "name": "inner", "kind": 2,
                "range": range(0, 0), "selectionRange": range(0, 8),
                "children": [{
                    "name": "Config", "kind": 23,
                    "range": range(1, 4), "selectionRange": range(1, 15),
                    "children": [
                        { "name": "name", "kind": 8,
                          "range": range(2, 8), "selectionRange": range(2, 8) },
                    ],
                }],
            },
            { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
        ]);
        let rope = ascii();

        let symbols = in_document(&result, Path::new("/w/src/main.rs"), rope.slice(..));

        assert_eq!(
            symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
            ["inner", "Config", "name", "main"]
        );
        assert_eq!(symbols[1].kind.label(), "struct");
        assert_eq!((symbols[1].line, symbols[1].column), (2, 16), "the name, not the whole item");
    }

    /// A malformed node is one row of a file's worth. Reading the array as a `Vec` would lose
    /// the other five hundred and report a file with nothing in it — and then read the answer
    /// as the flat shape, where every row lacks a `location` and is dropped as well.
    #[test]
    fn a_malformed_node_does_not_cost_the_rest_of_the_file() {
        let result = json!([
            { "name": "first", "kind": 12, "selectionRange": range(0, 0) },
            { "name": "no_kind_it_can_hold", "kind": 300, "selectionRange": range(1, 0) },
            { "name": "no_selection_range", "kind": 12, "range": range(2, 0) },
            {
                "name": "parent", "kind": 2, "selectionRange": range(3, 0),
                "children": [
                    { "name": "broken_child", "kind": 12 },
                    { "name": "good_child", "kind": 12, "selectionRange": range(4, 0) },
                ],
            },
        ]);
        let rope = ascii();

        let symbols = in_document(&result, Path::new("/w/a.rs"), rope.slice(..));

        assert_eq!(
            symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
            ["first", "parent", "good_child"],
            "a bad node costs itself, and a bad child does not cost its parent"
        );
    }

    /// The file is open and tracked, so there is text to convert the server's UTF-16 column
    /// against — and a name after an astral char is not where a raw column says it is.
    #[test]
    fn a_document_column_is_converted_against_the_file() {
        let rope = Rope::from_str("let 🦀_count = 1;\n");
        // "let " is four units and the crab is two, so the underscore is unit 6 and char 5.
        let result = json!([{ "name": "_count", "kind": 13, "selectionRange": range(0, 6) }]);

        let symbols = in_document(&result, Path::new("/w/a.rs"), rope.slice(..));

        assert_eq!(symbols[0].column, 6, "the column the editor counts, not the one on the wire");
    }

    /// Every row is in the file that was asked about, so naming it on each one says nothing.
    #[test]
    fn a_document_row_is_located_by_line_alone() {
        let result = json!([
            { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
        ]);
        let rope = ascii();

        let symbols = in_document(&result, Path::new("/w/src/main.rs"), rope.slice(..));

        assert_eq!(symbols[0].location(), "10");
        assert_eq!(
            symbols[0].filter_text(),
            "main",
            "the name is the whole of what is worth matching"
        );
    }

    /// A server that only has the flat shape sends it regardless of what the client asked for.
    #[test]
    fn the_flat_shape_is_read_too() {
        let result = json!([{
            "name": "main",
            "kind": 12,
            "location": { "uri": "file:///w/src/main.rs", "range": range(9, 3) },
        }]);
        let rope = ascii();

        let symbols = in_document(&result, Path::new("/w/src/main.rs"), rope.slice(..));

        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "main");
        assert_eq!(symbols[0].location(), "10", "still located by line: it is still one file");
    }

    #[test]
    fn a_workspace_row_says_which_file_it_is_in() {
        let result = json!([{
            "name": "Config",
            "kind": 23,
            "location": { "uri": "file:///w/src/inner.rs", "range": range(1, 15) },
        }]);

        let symbols = relative_to(Path::new("/w"), in_workspace(&result));

        assert_eq!(symbols[0].location(), "src/inner.rs:2");
        assert_eq!(
            symbols[0].filter_text(),
            "Config src/inner.rs",
            "the file is worth matching too"
        );
    }

    /// A `WorkspaceSymbol` may name only the file and wait to be asked where in it. Nothing
    /// here asks, and a row that cannot be jumped to is worse than no row.
    #[test]
    fn a_symbol_that_will_not_say_where_it_is_is_dropped() {
        let result = json!([
            { "name": "Lazy", "kind": 23, "location": { "uri": "file:///w/a.rs" } },
            {
                "name": "Config", "kind": 23,
                "location": { "uri": "file:///w/b.rs", "range": range(1, 0) },
            },
        ]);

        let symbols = in_workspace(&result);

        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "Config");
    }

    #[test]
    fn a_symbol_outside_the_filesystem_is_ignored() {
        let result = json!([
            { "name": "x", "kind": 13, "location": { "uri": "untitled:1", "range": range(0, 0) } },
        ]);

        assert!(in_workspace(&result).is_empty());
    }

    /// A path outside the workspace has no relative name worth showing.
    #[test]
    fn a_symbol_outside_the_workspace_keeps_its_whole_path() {
        let result = json!([{
            "name": "spawn",
            "kind": 12,
            "location": { "uri": "file:///deps/tokio/lib.rs", "range": range(4, 0) },
        }]);

        let symbols = relative_to(Path::new("/w"), in_workspace(&result));

        assert_eq!(symbols[0].location(), "/deps/tokio/lib.rs:5");
    }

    /// A server that looked and found nothing is not an error.
    #[test]
    fn nothing_found_is_not_a_failure() {
        let rope = ascii();

        assert!(in_document(&Value::Null, Path::new("/w/a.rs"), rope.slice(..)).is_empty());
        assert!(in_workspace(&json!([])).is_empty());
    }

    /// A kind this client has never heard of still renders, as a row with a blank kind rather
    /// than no row at all.
    #[test]
    fn an_unknown_kind_does_not_lose_the_symbol() {
        let result = json!([
            { "name": "odd", "kind": 99, "location": { "uri": "file:///w/a.rs",
              "range": range(0, 0) } },
        ]);

        let symbols = in_workspace(&result);

        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].kind.label(), "");
    }
}
