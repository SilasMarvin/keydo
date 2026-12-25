//! Symbols: what is in this file, and what is in the project by that name.

use std::any::Any;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

use gen_lsp_types::DocumentSymbol;
use gen_lsp_types::DocumentSymbolParams;
use gen_lsp_types::DocumentSymbolRequest;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::SymbolKind;
use gen_lsp_types::WorkDoneProgressParams;
use gen_lsp_types::WorkspaceSymbol;
use gen_lsp_types::WorkspaceSymbolLocation;
use gen_lsp_types::WorkspaceSymbolParams;
use gen_lsp_types::WorkspaceSymbolRequest;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::mode::Mode;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::QueryChangeCallback;
use keydo_types::WindowId;
use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::Gathered;
use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::ui::picker;
use crate::ui::picker::Located;
use crate::wire::capabilities::Feature;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::decode;
use crate::wire::position::approximate_column;
use crate::wire::position::column_in;
use crate::wire::uri;

/// Every server asked has answered a document symbol request.
pub(crate) struct DocumentSymbolsResolved;

impl Event for DocumentSymbolsResolved {
    type Payload = ResolvedSymbols;
    type Scope = InWindow;
}

pub(crate) struct ResolvedSymbols {
    /// `None` from a server whose answer arrived after the buffer closed.
    pub gathered: Gathered<Option<Vec<Symbol>>>,
}

/// The spec's own name for a symbol's kind, or nothing for one past the spec.
fn kind_label(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::File => "file",
        SymbolKind::Module => "module",
        SymbolKind::Namespace => "namespace",
        SymbolKind::Package => "package",
        SymbolKind::Class => "class",
        SymbolKind::Method => "method",
        SymbolKind::Property => "property",
        SymbolKind::Field => "field",
        SymbolKind::Constructor => "constructor",
        SymbolKind::Enum => "enum",
        SymbolKind::Interface => "interface",
        SymbolKind::Function => "function",
        SymbolKind::Variable => "variable",
        SymbolKind::Constant => "constant",
        SymbolKind::String => "string",
        SymbolKind::Number => "number",
        SymbolKind::Boolean => "boolean",
        SymbolKind::Array => "array",
        SymbolKind::Object => "object",
        SymbolKind::Key => "key",
        SymbolKind::Null => "null",
        SymbolKind::EnumMember => "variant",
        SymbolKind::Struct => "struct",
        SymbolKind::Event => "event",
        SymbolKind::Operator => "operator",
        SymbolKind::TypeParameter => "type param",
        SymbolKind::Custom(_) => "",
    }
}

/// One symbol, wherever it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Symbol {
    name: String,
    kind: SymbolKind,
    /// Absolute.
    path: PathBuf,
    /// 1-based, where the name is, or where the declaration starts when the server said only
    /// that.
    line: usize,
    column: usize,
    /// 1-based, the lines the whole declaration spans.
    spans: RangeInclusive<usize>,
    /// The path as the row shows it, relative to the workspace root. Empty for a single file.
    shown: String,
}

impl Symbol {
    fn location(&self) -> String {
        if self.shown.is_empty() {
            self.line.to_string()
        } else {
            format!("{}:{}", self.shown, self.line)
        }
    }
}

impl PickerItem for Symbol {
    fn filter_text(&self) -> String {
        if self.shown.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.shown)
        }
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
            .cell(kind_label(self.kind).to_string())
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

/// Everything in one file, flattened depth first.
pub(crate) fn in_document(result: Value, path: &Path, text: RopeSlice) -> Vec<Symbol> {
    // `SymbolInformation[]`, the flat shape, places each symbol by a `location`.
    let flat = result.get(0).is_some_and(|first| first.get("location").is_some());
    if flat {
        return in_workspace(result);
    }
    let mut symbols = Vec::new();
    for node in &tree(result) {
        flatten(node, path, text, &mut symbols);
    }
    symbols
}

/// Every server's symbols in file order, less any an earlier server already named: the same
/// name over lines that overlap. Lines rather than positions, since a tree answer places a
/// symbol at its name and a flat one at the start of its declaration, which can be a line of
/// attributes or a doc comment above it. An earlier server's symbol stands for one of a later
/// server's, so a `fn parse` inside a `mod parse` survives a server that named only the module.
///
/// `None` when every answer arrived after the buffer had closed, which leaves nothing to say.
fn merged(answers: &[(ServerKey, Option<Vec<Symbol>>)]) -> Option<Vec<Symbol>> {
    if !answers.is_empty() && answers.iter().all(|(_, symbols)| symbols.is_none()) {
        return None;
    }
    // Each earlier symbol's lines, and whether a later server's has been taken as it yet.
    let mut named: HashMap<&str, Vec<(&RangeInclusive<usize>, bool)>> = HashMap::new();
    let mut symbols = Vec::new();
    for answer in answers.iter().filter_map(|(_, symbols)| symbols.as_ref()) {
        // Against earlier servers only: one server naming a thing twice means two things.
        let mut new = Vec::new();
        for symbol in answer {
            let earlier = named.get_mut(symbol.name.as_str()).and_then(|spans| {
                spans.iter_mut().find(|(span, taken)| !*taken && overlap(span, &symbol.spans))
            });
            match earlier {
                Some((_, taken)) => *taken = true,
                None => new.push(symbol),
            }
        }
        for symbol in new {
            named.entry(&symbol.name).or_default().push((&symbol.spans, false));
            symbols.push(symbol.clone());
        }
    }
    // Stable, so a parent keeps its place before the children on its line.
    symbols.sort_by_key(|symbol| (symbol.line, symbol.column));
    Some(symbols)
}

fn overlap(a: &RangeInclusive<usize>, b: &RangeInclusive<usize>) -> bool {
    a.start() <= b.end() && b.start() <= a.end()
}

/// Every node of `items` that reads as a `DocumentSymbol`; a malformed one costs only its subtree.
fn tree(items: Value) -> Vec<DocumentSymbol> {
    let Value::Array(items) = items else { return Vec::new() };
    items
        .into_iter()
        .filter_map(|mut item| {
            let children = item.as_object_mut()?.remove("children");
            let node: DocumentSymbol = decode::item(item)?;
            Some(DocumentSymbol { children: children.map(tree), ..node })
        })
        .collect()
}

fn flatten(node: &DocumentSymbol, path: &Path, text: RopeSlice, into: &mut Vec<Symbol>) {
    let start = node.selection_range.start;
    let whole = node.range;
    into.push(Symbol {
        name: node.name.clone(),
        kind: node.kind,
        path: path.to_path_buf(),
        line: start.line as usize + 1,
        column: column_in(text, start),
        spans: whole.start.line as usize + 1..=whole.end.line as usize + 1,
        // Same file for every row.
        shown: String::new(),
    });
    for child in node.children.iter().flatten() {
        flatten(child, path, text, into);
    }
}

/// Everything in the project matching a query, `SymbolInformation` read as a `WorkspaceSymbol`.
pub(crate) fn in_workspace(result: Value) -> Vec<Symbol> {
    decode::items::<WorkspaceSymbol>(result)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|symbol| {
            // A `WorkspaceSymbol` without a range wants resolving; nothing here resolves.
            let WorkspaceSymbolLocation::Location(location) = symbol.location else {
                return None;
            };
            let path = uri::to_path(&location.uri.0)?;
            let (whole, info) = (location.range, symbol.base_symbol_information);
            let start = whole.start;
            Some(Symbol {
                name: info.name,
                kind: info.kind,
                path,
                line: start.line as usize + 1,
                column: approximate_column(start),
                spans: start.line as usize + 1..=whole.end.line as usize + 1,
                shown: String::new(),
            })
        })
        .collect()
}

/// Names every row's file against the workspace root.
pub(crate) fn relative_to(root: &Path, symbols: Vec<Symbol>) -> Vec<Symbol> {
    symbols
        .into_iter()
        .map(|symbol| Symbol { shown: picker::under_root(root, &symbol.path), ..symbol })
        .collect()
}

pub(crate) type SymbolsWidget = PickerWidget<NucleoMatcher<Symbol>, Symbol>;

pub(crate) struct SymbolsMode;

impl Mode for SymbolsMode {
    const ID: &'static str = "keydo_lsp.symbols";
    const TITLE: &'static str = "Symbols";
    const DESCRIPTION: &'static str = "Pick a symbol to jump to.";
    type Widget = SymbolsWidget;
}

register_mode!(SymbolsMode);

/// Where the open project searches are putting their results, keyed by batch.
pub(crate) type Results = Arc<Mutex<HashMap<u64, Search>>>;

/// One open project search.
pub(crate) struct Search {
    /// Which query the injector belongs to, bumped per query.
    generation: u64,
    injector: PickerInjector<Symbol>,
}

/// What the picker asks and the plugin answers.
#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct Query {
    /// The open search asking.
    pub batch: u64,
    /// Which of that search's queries this is.
    pub generation: u64,
    /// What was typed.
    pub text: String,
}

/// Takes a closed search's slot away with it.
struct Registration {
    results: Results,
    batch: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        lock(&self.results).remove(&self.batch);
    }
}

fn lock(results: &Results) -> MutexGuard<'_, HashMap<u64, Search>> {
    results.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Which searches still have a picker open.
pub(crate) fn open_searches(results: &Results) -> HashSet<u64> {
    lock(results).keys().copied().collect()
}

/// The injector for `batch` at `generation`, if that is still the query it is showing.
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
        ColumnSpec::new("Location", Constraint::Percentage(100 - name_width)).truncate_start(),
    ]
}

/// Mounts the picker over one file's symbols.
pub(crate) fn mount_document(ctx: &mut CtxMut<'_, InWindow>, symbols: Vec<Symbol>) {
    let config = PickerConfig {
        title: format!("Document Symbols ({})", symbols.len()),
        placeholder: "Filter symbols…".into(),
        columns: columns(60),
        preview: Some(Box::new(picker::file_preview::<Symbol>(ctx.read_only()))),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };
    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (SymbolsWidget, _) = PickerWidget::new(config, None, None, dispatch);
    for symbol in symbols {
        injector.push(symbol);
    }
    widget.open::<SymbolsMode>(ctx);
}

/// Mounts the picker over the project, empty until something is typed.
pub(crate) fn mount_workspace(ctx: &mut CtxMut<'_, InWindow>, batch: u64, results: Results) {
    let window_id = ctx.window_id();
    let config = PickerConfig {
        title: "Workspace Symbols".into(),
        placeholder: "Search the project…".into(),
        columns: columns(45),
        preview: Some(Box::new(picker::file_preview::<Symbol>(ctx.read_only()))),
        // Every keystroke would otherwise be a question for the server.
        debounce_ms: 150,
        recreate_injector_on_query_change: true,
    };

    let dispatch = ctx.dispatch().clone();
    let on_query_change = search_as_typed(dispatch.clone(), window_id, batch, results);
    let (widget, _injector): (SymbolsWidget, _) =
        PickerWidget::new(config, None, Some(on_query_change), dispatch);
    widget.open::<SymbolsMode>(ctx);
}

/// Asks the plugin, in `window_id`, to search for each query typed into `batch`'s picker.
fn search_as_typed(
    dispatch: DispatchBus,
    window_id: WindowId,
    batch: u64,
    results: Results,
) -> QueryChangeCallback<Symbol> {
    let registration = Registration { results, batch };
    Arc::new(move |query, injector| {
        // A new generation keeps the last query's answer from arriving under this one.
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
        let asked = Query { batch, generation, text: query.to_string() };
        dispatch.dispatch_action_in::<SearchWorkspaceSymbols>(window_id, asked);
    })
}

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenDocumentSymbols;

impl Action for OpenDocumentSymbols {
    const ID: &'static str = "keydo_lsp.open_document_symbols";
    const TITLE: &'static str = "Open Document Symbols";
    const DESCRIPTION: &'static str = "List the symbols in this file.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenDocumentSymbols, crate::LspPlugin::open_document_symbols);

pub(crate) struct OpenDocumentSymbolsPane;

impl Action for OpenDocumentSymbolsPane {
    const ID: &'static str = "keydo_lsp.open_document_symbols_pane";
    const TITLE: &'static str = "Open Document Symbols Pane";
    const DESCRIPTION: &'static str = "Open a pane listing the symbols a server answered with.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenDocumentSymbolsPane, crate::LspPlugin::open_document_symbols_pane);

pub(crate) struct ShowDocumentSymbols;

impl Action for ShowDocumentSymbols {
    const ID: &'static str = "keydo_lsp.show_document_symbols";
    const TITLE: &'static str = "Show Document Symbols";
    const DESCRIPTION: &'static str = "Show the document symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowDocumentSymbols, crate::LspPlugin::show_document_symbols);

pub struct OpenWorkspaceSymbols;

impl Action for OpenWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.open_workspace_symbols";
    const TITLE: &'static str = "Open Workspace Symbols";
    const DESCRIPTION: &'static str = "Search the project's symbols by name.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenWorkspaceSymbols, crate::LspPlugin::open_workspace_symbols);

pub(crate) struct ShowWorkspaceSymbols;

impl Action for ShowWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.show_workspace_symbols";
    const TITLE: &'static str = "Show Workspace Symbols";
    const DESCRIPTION: &'static str = "Show the workspace symbols picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowWorkspaceSymbols, crate::LspPlugin::show_workspace_symbols);

/// Asks the servers for what was typed into an open project search.
pub(crate) struct SearchWorkspaceSymbols;

impl Action for SearchWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.search_workspace_symbols";
    const TITLE: &'static str = "Search Workspace Symbols";
    const DESCRIPTION: &'static str = "Ask the language servers for an open search's query.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<Query>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(SearchWorkspaceSymbols, crate::LspPlugin::search_workspace_symbols);

pub(crate) fn spawn_document_float(ctx: Ctx<'_, InWindow>, batch: u64) -> anyhow::Result<()> {
    picker::spawn_float(ctx, format!("{} {batch}", ShowDocumentSymbols::ID))
}

pub(crate) fn spawn_workspace_float(ctx: Ctx<'_, InWindow>, batch: u64) -> anyhow::Result<()> {
    picker::spawn_float(ctx, format!("{} {batch}", ShowWorkspaceSymbols::ID))
}

pub(crate) struct OpenSelectedSymbol;

impl Action for OpenSelectedSymbol {
    const ID: &'static str = "keydo_lsp.open_selected_symbol";
    const TITLE: &'static str = "Open Selected Symbol";
    const DESCRIPTION: &'static str =
        "Go to the selected symbol in the window the picker was opened from.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_action!(OpenSelectedSymbol, in SymbolsMode, picker::open_selected);

pub(crate) struct NextSymbolItem;

impl Action for NextSymbolItem {
    const ID: &'static str = "keydo_lsp.next_symbol_item";
    const TITLE: &'static str = "Next Symbol Item";
    const DESCRIPTION: &'static str = "Move to the next symbol in the list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_action!(NextSymbolItem, in SymbolsMode, SymbolsWidget::select_next);

pub(crate) struct PrevSymbolItem;

impl Action for PrevSymbolItem {
    const ID: &'static str = "keydo_lsp.prev_symbol_item";
    const TITLE: &'static str = "Previous Symbol Item";
    const DESCRIPTION: &'static str = "Move to the previous symbol in the list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_action!(PrevSymbolItem, in SymbolsMode, SymbolsWidget::select_prev);

pub(crate) struct CancelSymbols;

impl Action for CancelSymbols {
    const ID: &'static str = "keydo_lsp.cancel_symbols";
    const TITLE: &'static str = "Cancel Symbols";
    const DESCRIPTION: &'static str = "Close the symbols picker.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<SymbolsWidget>;
}

register_action!(CancelSymbols, in SymbolsMode, SymbolsWidget::cancel);

impl LspPlugin {
    /// Asks every attached server that offers it what is in this file.
    pub(crate) fn open_document_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::DocumentSymbol, window_id);
        let Some(buffer_id) = ctx.active_buffer_id() else {
            return Ok(());
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            self.say_unwatched(buffer_id, ctx.dispatch());
            return Ok(());
        };
        let path = tracked.path.clone();
        let params = DocumentSymbolParams {
            text_document: tracked.document(),
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        // Converting the answer's UTF-16 columns needs the text.
        let buffers = ctx.buffers().clone();
        self.ask_all::<DocumentSymbolRequest, _>(
            window_id,
            buffer_id,
            params,
            move |_, result| {
                let buffer = buffers.get(buffer_id)?;
                let buffer = buffer.read();
                Some(in_document(result, &path, buffer.rope().slice(..)))
            },
            move |gathered| {
                dispatch.dispatch_event_in::<DocumentSymbolsResolved>(
                    window_id,
                    ResolvedSymbols { gathered },
                );
            },
        )
    }

    /// Opens one picker on every server's symbols, in the window that asked.
    pub(crate) fn on_document_symbols_resolved(
        &mut self,
        resolved: &ResolvedSymbols,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::DocumentSymbol, ctx.window_id(), gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let Some(symbols) = merged(&gathered.answers) else { return Ok(()) };
        if symbols.is_empty() {
            if let Some(notification) =
                gathered.why_empty("Nothing in this file the server can name")
            {
                ctx.dispatch().dispatch_event::<UserNotification>(notification);
            }
            return Ok(());
        }
        let batch = self.document_symbols.park(symbols);
        ctx.dispatch_action_here::<OpenDocumentSymbolsPane>(picker::BatchArgs { batch });
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_document_symbols_pane(
        &mut self,
        payload: &ClapParams<picker::BatchArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        spawn_document_float(ctx.read_only(), payload.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_document_symbols(
        &mut self,
        payload: &ClapParams<picker::BatchArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some(symbols) = self.document_symbols.claim(payload.batch) else {
            return Ok(());
        };
        mount_document(ctx, symbols);
        Ok(())
    }

    /// Opens the project search.
    pub(crate) fn open_workspace_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        if !self.any_server_offers(WorkspaceSymbolRequest::FEATURE) {
            if let Some(buffer_id) = ctx.active_buffer_id()
                && !self.tracked.contains_key(&buffer_id)
            {
                self.say_unwatched(buffer_id, ctx.dispatch());
                return Ok(());
            }
            return Err(crate::nobody_offers(WorkspaceSymbolRequest::FEATURE));
        }
        self.next_search += 1;
        spawn_workspace_float(ctx.read_only(), self.next_search)
    }

    /// Mounts the empty project search, in the floating client.
    pub(crate) fn show_workspace_symbols(
        &mut self,
        payload: &ClapParams<picker::BatchArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        mount_workspace(ctx, payload.batch, Arc::clone(&self.workspace_symbol_results));
        Ok(())
    }

    /// One project search, sent as the query changes.
    pub(crate) fn search_workspace_symbols(
        &mut self,
        payload: &ClapParams<Query>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let query = &**payload;
        let root = ctx.origin_root().to_path_buf();
        let servers: Vec<ServerKey> = self
            .capabilities
            .iter()
            .filter(|(_, caps)| WorkspaceSymbolRequest::FEATURE.offered_by(caps))
            .map(|(attached, _)| attached.clone())
            .collect();
        // A closed picker took its slot with it.
        let open = open_searches(&self.workspace_symbol_results);
        self.in_flight_workspace_symbols.retain(|(batch, _), _| open.contains(batch));
        for attached in servers {
            // This search's query moved on.
            let asking = (query.batch, attached.clone());
            if let Some(previous) = self.in_flight_workspace_symbols.remove(&asking) {
                self.servers.cancel(&attached, previous);
            }
            let results = Arc::clone(&self.workspace_symbol_results);
            let dispatch = ctx.dispatch().clone();
            let server_name = attached.name.clone();
            let root = root.clone();
            let (batch, generation) = (query.batch, query.generation);
            let params = WorkspaceSymbolParams {
                query: query.text.clone(),
                ..WorkspaceSymbolParams::default()
            };
            let asked_id = self.servers.next_request_id();
            self.servers.request::<WorkspaceSymbolRequest>(
                &attached,
                asked_id,
                &params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        Err(failure) => {
                            return Self::report_failure(&dispatch, &server_name, &failure);
                        }
                    };
                    // A cancel is best-effort: drop an answer whose picker closed or moved on.
                    let Some(injector) = injector_for(&results, batch, generation) else {
                        return;
                    };
                    for found in relative_to(&root, in_workspace(result)) {
                        injector.push(found);
                    }
                }),
            );
            self.in_flight_workspace_symbols.insert(asking, asked_id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
