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
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::deps::clap;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::WindowId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::QueryChangeCallback;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::position::Range;
use crate::uri;

/// A server answered a document symbol request.
pub struct DocumentSymbolsResolved;

impl KeydoEvent for DocumentSymbolsResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedSymbols;
}

pub struct ResolvedSymbols {
    pub window_id: WindowId,
    pub symbols: Vec<Symbol>,
}

/// `SymbolKind`, as a number on the wire. Kept as the number so a kind this client has never
/// heard of still renders as something rather than being dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind(u8);

impl Kind {
    /// The spec's own name for it, short enough for a column.
    pub fn label(self) -> &'static str {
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
pub struct Symbol {
    name: String,
    kind: Kind,
    /// Absolute, because that is what opening it takes.
    path: PathBuf,
    /// 1-based, as the open-file action counts.
    line: usize,
    column: usize,
    /// What the right-hand column says: a line number when every row is in the same file, and
    /// a path and line when they are not.
    location: String,
    /// The name, and the file when that is worth searching too.
    filter: String,
}

impl PickerItem for Symbol {
    fn filter_text(&self) -> String {
        self.filter.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
            .cell(self.kind.label().to_string())
            .cell(self.name.clone())
            .cell(self.location.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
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
    #[serde(default)]
    children: Option<Vec<WireDocumentSymbol>>,
}

/// `SymbolInformation`, and the `WorkspaceSymbol` that replaced it: the flat shape, which
/// names its own file because the answer spans the project.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSymbolInformation {
    name: String,
    #[serde(default)]
    kind: u8,
    location: WireLocation,
}

#[derive(Debug, Deserialize)]
struct WireLocation {
    uri: String,
    /// Absent on a `WorkspaceSymbol` the server wants resolved before it will say where it is.
    #[serde(default)]
    range: Option<Range>,
}

/// Everything in one file, flattened depth first.
///
/// The answer is `DocumentSymbol[] | SymbolInformation[] | null`. The two are told apart by
/// `location`, which only the flat one has.
pub fn in_document(result: &Value, path: &Path) -> Vec<Symbol> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    if let Ok(tree) = serde_json::from_value::<Vec<WireDocumentSymbol>>(Value::Array(items.clone()))
    {
        let mut flat = Vec::new();
        for node in &tree {
            flatten(node, path, &mut flat);
        }
        return flat;
    }
    in_workspace(result)
        .into_iter()
        // Same file for every row, so the path would be the same noise on each one.
        .map(|symbol| Symbol {
            location: symbol.line.to_string(),
            filter: symbol.name.clone(),
            ..symbol
        })
        .collect()
}

fn flatten(node: &WireDocumentSymbol, path: &Path, into: &mut Vec<Symbol>) {
    into.push(Symbol {
        name: node.name.clone(),
        kind: Kind(node.kind),
        path: path.to_path_buf(),
        line: node.selection_range.start.line + 1,
        column: node.selection_range.start.character + 1,
        location: (node.selection_range.start.line + 1).to_string(),
        filter: node.name.clone(),
    });
    for child in node.children.iter().flatten() {
        flatten(child, path, into);
    }
}

/// Everything in the project matching a query.
pub fn in_workspace(result: &Value) -> Vec<Symbol> {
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
            let range = wire.location.range?;
            let line = range.start.line + 1;
            let name = wire.name;
            Some(Symbol {
                location: format!("{}:{line}", path.display()),
                filter: format!("{name} {}", path.display()),
                name,
                kind: Kind(wire.kind),
                path,
                line,
                column: range.start.character + 1,
            })
        })
        .collect()
}

/// Shortens every row's path against the workspace root, now that they are all in hand.
pub(crate) fn relative_to(root: &Path, symbols: Vec<Symbol>) -> Vec<Symbol> {
    symbols
        .into_iter()
        .map(|symbol| {
            let shown =
                symbol.path.strip_prefix(root).unwrap_or(&symbol.path).display().to_string();
            Symbol {
                location: format!("{shown}:{}", symbol.line),
                filter: format!("{} {shown}", symbol.name),
                ..symbol
            }
        })
        .collect()
}

pub type SymbolsWidget = PickerWidget<NucleoMatcher<Symbol>, Symbol>;

pub struct SymbolsMode;

register_mode! {
    SymbolsMode {
        const ID: &'static str = "keydo_lsp.symbols";
        const TITLE: &'static str = "Symbols";
        const DESCRIPTION: &'static str = "Pick a symbol to jump to.";
        type Widget = SymbolsWidget;
    }
}

/// Where a mounted workspace picker is putting its results.
///
/// The query arrives in the picker and the answer arrives on a server's task, and neither can
/// reach the other. The picker builds a fresh injector for each query — that is what clears the
/// last answer off the screen — and leaves it here for whoever is about to answer.
pub type Results = Arc<Mutex<Option<PickerInjector<Symbol>>>>;

fn columns(name_width: u16) -> Vec<ColumnSpec> {
    vec![
        ColumnSpec::new("Kind", Constraint::Length(11)),
        ColumnSpec::new("Name", Constraint::Percentage(name_width)),
        // Truncated from the start, so a path too long to fit loses its root rather than the
        // file and line that say which symbol this is.
        ColumnSpec::new("Location", Constraint::Percentage(100 - name_width)).truncate_start(),
    ]
}

fn focus(ctx: &mut dyn ExecutionContext, widget: SymbolsWidget) {
    let handle = ctx.window().set_main_focus::<SymbolsMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus the symbols picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(SymbolsWidget::on_refresh);
}

/// Mounts the picker over one file's symbols, all of them already in hand.
pub(crate) fn mount_document(ctx: &mut dyn ExecutionContext, symbols: Vec<Symbol>) {
    let preview = FilePreviewWidget::new(
        // The preview counts lines from zero and a symbol counts from one.
        Box::new(|symbol: &Symbol| {
            FileTarget::new(symbol.path.clone(), Some(symbol.line.saturating_sub(1)))
        }),
        &*ctx,
    );
    let config = PickerConfig {
        title: format!("Document Symbols ({})", symbols.len()),
        placeholder: "Filter symbols…".into(),
        columns: columns(60),
        preview: Some(Box::new(preview)),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (SymbolsWidget, _) = PickerWidget::new(config, None, None, dispatch);
    for symbol in symbols {
        injector.push(symbol);
    }
    focus(ctx, widget);
}

/// Mounts the picker over the project, with nothing in it: there is no answer until there is a
/// question, and the question is whatever gets typed.
pub(crate) fn mount_workspace(ctx: &mut dyn ExecutionContext, results: Results) {
    let preview = FilePreviewWidget::new(
        // The preview counts lines from zero and a symbol counts from one.
        Box::new(|symbol: &Symbol| {
            FileTarget::new(symbol.path.clone(), Some(symbol.line.saturating_sub(1)))
        }),
        &*ctx,
    );
    let config = PickerConfig {
        title: "Workspace Symbols".into(),
        placeholder: "Search the project…".into(),
        columns: columns(45),
        preview: Some(Box::new(preview)),
        // A keystroke is a question for the server, so they are not sent per keystroke.
        debounce_ms: 150,
        recreate_injector_on_query_change: true,
    };

    let dispatch = ctx.dispatch().clone();
    // An event rather than an action, because a query is news and not an instruction to this
    // window: what answers it is the plugin, which is nowhere near here.
    let on_query_change: QueryChangeCallback<Symbol> = Arc::new({
        let dispatch = dispatch.clone();
        move |query, injector| {
            // Where this query's answer goes. Set before asking, so an answer can never find
            // the injector of the query before it.
            *results.lock().expect("not poisoned") = Some(injector.clone());
            // An empty query asks a server for everything it has, which is not a search.
            if query.trim().is_empty() {
                return;
            }
            dispatch.dispatch_event::<WorkspaceSymbolQuery>(query.to_string());
        }
    });

    let (widget, _injector): (SymbolsWidget, _) =
        PickerWidget::new(config, None, Some(on_query_change), dispatch);
    focus(ctx, widget);
}

fn open_selected(
    picker: &mut SymbolsWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<SymbolsWidget> {
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path,
            position: Some(FilePosition { line: item.line, column: Some(item.column) }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(origin, invocation);
        }
    }
    picker.close();
    ctx.window().remove_widget(widget_id);
    Ok(WidgetActionOutcome::Done)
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

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct BatchArgs {
    /// Which answer to show. A pane launched for one question does not show another's.
    pub batch: u64,
}

/// Internal: dispatched to the window that asked, once an answer is in hand.
pub struct OpenDocumentSymbols;

impl KeydoAction for OpenDocumentSymbols {
    const ID: &'static str = "keydo_lsp.open_document_symbols";
    const TITLE: &'static str = "Open Document Symbols";
    const DESCRIPTION: &'static str = "Open the document symbols picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenDocumentSymbols, crate::LspPlugin::open_document_symbols);

/// Internal: run by the floating client, in the window that will hold the picker.
pub struct ShowDocumentSymbols;

impl KeydoAction for ShowDocumentSymbols {
    const ID: &'static str = "keydo_lsp.show_document_symbols";
    const TITLE: &'static str = "Show Document Symbols";
    const DESCRIPTION: &'static str = "Mount the document symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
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
pub struct ShowWorkspaceSymbols;

impl KeydoAction for ShowWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.show_workspace_symbols";
    const TITLE: &'static str = "Show Workspace Symbols";
    const DESCRIPTION: &'static str = "Mount the workspace symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowWorkspaceSymbols, crate::LspPlugin::show_workspace_symbols);

/// What was typed into an open project search.
pub struct WorkspaceSymbolQuery;

impl KeydoEvent for WorkspaceSymbolQuery {
    type Scope = keydo_core::event::Global;
    type Payload = String;
}

/// Launches a floating client that will run `action`.
fn spawn_float(ctx: &mut dyn ExecutionContext, action: String) -> PluginActionResult {
    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg(action);
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

pub(crate) fn spawn_document_float(
    ctx: &mut dyn ExecutionContext,
    batch: u64,
) -> PluginActionResult {
    spawn_float(ctx, format!("{} {batch}", ShowDocumentSymbols::ID))
}

pub(crate) fn spawn_workspace_float(ctx: &mut dyn ExecutionContext) -> PluginActionResult {
    spawn_float(ctx, ShowWorkspaceSymbols::ID.to_string())
}

pub struct OpenSymbolSelection;

impl KeydoAction for OpenSymbolSelection {
    const ID: &'static str = "keydo_lsp.symbols.open";
    const TITLE: &'static str = "Open Symbol";
    const DESCRIPTION: &'static str = "Jump to the selected symbol in the originating window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_widget_action_in!(OpenSymbolSelection, SymbolsMode, open_selected);

pub struct NextSymbol;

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

pub struct PrevSymbol;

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

pub struct CancelSymbols;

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
    use serde_json::json;

    use super::*;

    fn range(line: usize, character: usize) -> Value {
        json!({
            "start": { "line": line, "character": character },
            "end": { "line": line, "character": character + 4 },
        })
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

        let symbols = in_document(&result, Path::new("/w/src/main.rs"));

        assert_eq!(
            symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
            ["inner", "Config", "name", "main"]
        );
        assert_eq!(symbols[1].kind.label(), "struct");
        assert_eq!((symbols[1].line, symbols[1].column), (2, 16), "the name, not the whole item");
    }

    /// Every row is in the file that was asked about, so naming it on each one says nothing.
    #[test]
    fn a_document_row_is_located_by_line_alone() {
        let result = json!([
            { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
        ]);

        let symbols = in_document(&result, Path::new("/w/src/main.rs"));

        assert_eq!(symbols[0].location, "10");
        assert_eq!(symbols[0].filter, "main", "the name is the whole of what is worth matching");
    }

    /// A server that only has the flat shape sends it regardless of what the client asked for.
    #[test]
    fn the_flat_shape_is_read_too() {
        let result = json!([{
            "name": "main",
            "kind": 12,
            "location": { "uri": "file:///w/src/main.rs", "range": range(9, 3) },
        }]);

        let symbols = in_document(&result, Path::new("/w/src/main.rs"));

        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "main");
        assert_eq!(symbols[0].location, "10", "still located by line: it is still one file");
    }

    #[test]
    fn a_workspace_row_says_which_file_it_is_in() {
        let result = json!([{
            "name": "Config",
            "kind": 23,
            "location": { "uri": "file:///w/src/inner.rs", "range": range(1, 15) },
        }]);

        let symbols = relative_to(Path::new("/w"), in_workspace(&result));

        assert_eq!(symbols[0].location, "src/inner.rs:2");
        assert_eq!(symbols[0].filter, "Config src/inner.rs", "the file is worth matching too");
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

        assert_eq!(symbols[0].location, "/deps/tokio/lib.rs:5");
    }

    /// A server that looked and found nothing is not an error.
    #[test]
    fn nothing_found_is_not_a_failure() {
        assert!(in_document(&Value::Null, Path::new("/w/a.rs")).is_empty());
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
