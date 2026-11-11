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
use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::keymap::ParamsSource;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::clap;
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

impl KeydoEvent for DocumentSymbolsResolved {
    type Payload = ResolvedSymbols;
}

pub(crate) struct ResolvedSymbols {
    pub window_id: WindowId,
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

register_mode! {
    SymbolsMode {
        const ID: &'static str = "keydo_lsp.symbols";
        const TITLE: &'static str = "Symbols";
        const DESCRIPTION: &'static str = "Pick a symbol to jump to.";
        type Widget = SymbolsWidget;
    }
}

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

/// Mounts the picker over the project, empty until something is typed.
pub(crate) fn mount_workspace(ctx: &mut dyn ExecutionContext, batch: u64, results: Results) {
    let Some(window_id) = ctx.current_window_id() else { return };
    let config = PickerConfig {
        title: "Workspace Symbols".into(),
        placeholder: "Search the project…".into(),
        columns: columns(45),
        preview: Some(Box::new(picker::file_preview::<Symbol>(&*ctx))),
        // Every keystroke would otherwise be a question for the server.
        debounce_ms: 150,
        recreate_injector_on_query_change: true,
    };

    let dispatch = ctx.dispatch().clone();
    let on_query_change = search_as_typed(dispatch.clone(), window_id, batch, results);
    let (widget, _injector): (SymbolsWidget, _) =
        PickerWidget::new(config, None, Some(on_query_change), dispatch);
    picker::focus::<SymbolsMode, _, _>(ctx, widget, "symbols");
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
        let asked: <SearchWorkspaceSymbols as KeydoAction>::Params =
            Query { batch, generation, text: query.to_string() }.into();
        // Built here, not resolved: the picker hands its callback no registry.
        let invocation = ActionInvocation {
            action: ActionId::new(SearchWorkspaceSymbols::ID),
            params: ParamsSource::static_value(asked),
            dispatch: None,
        };
        dispatch.dispatch_action_to(window_id, invocation);
    })
}

// ── Actions ─────────────────────────────────────────────────────────────────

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

/// Asks the servers for what was typed into an open project search.
pub(crate) struct SearchWorkspaceSymbols;

impl KeydoAction for SearchWorkspaceSymbols {
    const ID: &'static str = "keydo_lsp.search_workspace_symbols";
    const TITLE: &'static str = "Search Workspace Symbols";
    const DESCRIPTION: &'static str = "Ask the language servers for an open search's query.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<Query>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(SearchWorkspaceSymbols, crate::LspPlugin::search_workspace_symbols);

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

impl LspPlugin {
    /// Asks every attached server that offers it what is in this file.
    pub(crate) fn document_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::DocumentSymbol, window_id);
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let path = tracked.path.clone();
        let params = DocumentSymbolParams {
            text_document: tracked.document(),
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        // Converting the answer's UTF-16 columns needs the text.
        let buffers = Arc::clone(ctx.buffers());
        self.ask_all::<DocumentSymbolRequest, _>(
            window_id,
            buffer_id,
            params,
            move |_, result| {
                let buffer = buffers.get(buffer_id)?;
                let buffer = buffer.read();
                Some(in_document(result, &path, buffer.rope.slice(..)))
            },
            move |gathered| {
                dispatch.dispatch_event::<DocumentSymbolsResolved>(ResolvedSymbols {
                    window_id,
                    gathered,
                });
            },
        )
    }

    /// Opens one picker on every server's symbols, in the window that asked.
    pub(crate) fn on_document_symbols_resolved(
        &mut self,
        resolved: &ResolvedSymbols,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::DocumentSymbol, resolved.window_id, gathered.id) {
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
        let request =
            ActionRequest::typed_plugin::<OpenDocumentSymbols, _>(picker::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_document_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        spawn_document_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_document_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(symbols) = self.document_symbols.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        mount_document(ctx, symbols);
        Ok(PluginActionOutcome::Done)
    }

    /// Opens the project search.
    pub(crate) fn workspace_symbols(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        if !self.any_server_offers(WorkspaceSymbolRequest::FEATURE) {
            return Err(crate::nobody_offers(WorkspaceSymbolRequest::FEATURE));
        }
        self.next_search += 1;
        spawn_workspace_float(ctx, self.next_search)
    }

    /// Mounts the empty project search, in the floating client.
    pub(crate) fn show_workspace_symbols(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        mount_workspace(ctx, payload.params.batch, Arc::clone(&self.workspace_symbol_results));
        Ok(PluginActionOutcome::Done)
    }

    /// One project search, sent as the query changes.
    pub(crate) fn search_workspace_symbols(
        &mut self,
        payload: &ParsedActionParams<Query>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let query = &payload.params;
        let root = ctx.workspace().active_root().clone();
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
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use keydo_core::test::runtime::Recorder;
    use ropey::Rope;
    use serde_json::json;

    use super::*;

    /// The queries the plugin was asked to search for, oldest first.
    fn asked(recorder: &Recorder) -> Vec<(u64, u64, String)> {
        recorder
            .take_actions()
            .into_iter()
            .map(|invocation| {
                assert_eq!(invocation.action, ActionId::new(SearchWorkspaceSymbols::ID));
                let ParamsSource::Static(params) = invocation.params else {
                    panic!("a search carries its query");
                };
                let query = params.downcast_ref::<ParsedActionParams<Query>>().expect("a query");
                let query = &query.params;
                (query.batch, query.generation, query.text.clone())
            })
            .collect()
    }

    #[test]
    fn each_query_typed_into_a_project_search_asks_the_plugin_to_search_for_it() {
        let recorder = Arc::new(Recorder::default());
        let dispatch = DispatchBus::new(recorder.clone());
        let results = Results::default();
        let config = PickerConfig {
            title: String::new(),
            placeholder: String::new(),
            columns: columns(45),
            preview: None,
            debounce_ms: 0,
            recreate_injector_on_query_change: true,
        };
        let (_widget, injector): (SymbolsWidget, _) =
            PickerWidget::new(config, None, None, dispatch.clone());
        let typed = search_as_typed(dispatch, 3, 7, Arc::clone(&results));

        typed("par", &injector);
        typed("  ", &injector);
        typed("parse", &injector);

        assert_eq!(
            asked(&recorder),
            [(7, 1, "par".to_string()), (7, 3, "parse".to_string())],
            "an empty query is not a search, and still moves the generation on"
        );
        assert!(injector_for(&results, 7, 3).is_some(), "the newest query's answers are wanted");
        assert!(injector_for(&results, 7, 1).is_none(), "and the first one's no longer");
    }

    fn range(line: usize, character: usize) -> Value {
        json!({
            "start": { "line": line, "character": character },
            "end": { "line": line, "character": character + 4 },
        })
    }

    /// Twelve wide ASCII lines, so a column in it is the column the server counted.
    fn ascii() -> Rope {
        Rope::from_str(&format!("{}\n", "x".repeat(40)).repeat(12))
    }

    /// A symbol whose declaration is its one line.
    fn named(name: &str, line: usize, column: usize) -> Symbol {
        declared(name, line, column, line..=line)
    }

    fn declared(name: &str, line: usize, column: usize, spans: RangeInclusive<usize>) -> Symbol {
        Symbol {
            name: name.into(),
            kind: SymbolKind::Function,
            path: PathBuf::from("/w/a.py"),
            line,
            column,
            spans,
            shown: String::new(),
        }
    }

    fn server(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    #[test]
    fn two_servers_symbols_make_one_list_without_repeats() {
        let answers = [
            (server("pyright"), Some(vec![named("main", 1, 5), named("helper", 9, 5)])),
            (server("ruff"), Some(vec![named("main", 1, 5), named("helper", 20, 5)])),
        ];

        assert_eq!(
            merged(&answers),
            Some(vec![named("main", 1, 5), named("helper", 9, 5), named("helper", 20, 5)]),
            "the same name elsewhere is another symbol"
        );
    }

    #[test]
    fn a_symbol_placed_at_its_name_and_at_its_declaration_is_one_symbol() {
        // A tree answer names the line `def main` is on; a flat one the decorator above it.
        let answers = [
            (server("pyright"), Some(vec![declared("main", 2, 5, 1..=4)])),
            (server("jedi"), Some(vec![declared("main", 1, 1, 1..=4)])),
        ];

        assert_eq!(merged(&answers), Some(vec![declared("main", 2, 5, 1..=4)]));
    }

    #[test]
    fn one_server_naming_the_same_thing_inside_itself_keeps_both() {
        let answers = [(
            server("pyright"),
            Some(vec![declared("parse", 1, 7, 1..=9), declared("parse", 3, 9, 3..=5)]),
        )];

        assert_eq!(merged(&answers).map(|symbols| symbols.len()), Some(2));
    }

    #[test]
    fn a_symbol_inside_one_of_the_same_name_survives_a_server_that_named_only_the_outer() {
        let answers = [
            (server("pyright"), Some(vec![declared("parse", 1, 5, 1..=9)])),
            (
                server("jedi"),
                Some(vec![declared("parse", 1, 5, 1..=9), declared("parse", 3, 9, 3..=5)]),
            ),
        ];

        assert_eq!(
            merged(&answers),
            Some(vec![declared("parse", 1, 5, 1..=9), declared("parse", 3, 9, 3..=5)])
        );
    }

    #[test]
    fn merged_symbols_are_in_the_order_the_file_reads_in() {
        let answers = [
            (server("pyright"), Some(vec![named("helper", 9, 5)])),
            (server("ruff"), Some(vec![named("main", 1, 5)])),
        ];

        assert_eq!(merged(&answers), Some(vec![named("main", 1, 5), named("helper", 9, 5)]));
    }

    #[test]
    fn answers_that_all_outlived_the_buffer_say_nothing() {
        let answers = [(server("pyright"), None), (server("ruff"), None)];

        assert_eq!(merged(&answers), None, "not \"nothing in this file\"");
    }

    #[test]
    fn one_answer_read_before_the_buffer_closed_is_still_shown() {
        let answers =
            [(server("pyright"), None), (server("ruff"), Some(vec![named("main", 1, 5)]))];

        assert_eq!(merged(&answers), Some(vec![named("main", 1, 5)]));
    }

    #[test]
    fn servers_that_all_failed_leave_the_failure_to_be_told() {
        assert_eq!(merged(&[]), Some(Vec::new()));
    }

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

        let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

        assert_eq!(
            symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
            ["inner", "Config", "name", "main"]
        );
        assert_eq!(kind_label(symbols[1].kind), "struct");
        assert_eq!((symbols[1].line, symbols[1].column), (2, 16), "the name, not the whole item");
    }

    #[test]
    fn a_malformed_node_does_not_cost_the_rest_of_the_file() {
        let result = json!([
            { "name": "first", "kind": 12, "range": range(0, 0), "selectionRange": range(0, 0) },
            {
                "name": "kind_is_not_a_number", "kind": "struct",
                "range": range(1, 0), "selectionRange": range(1, 0),
            },
            { "name": "no_selection_range", "kind": 12, "range": range(2, 0) },
            {
                "name": "parent", "kind": 2, "range": range(3, 0), "selectionRange": range(3, 0),
                "children": [
                    { "name": "broken_child", "kind": 12 },
                    {
                        "name": "good_child", "kind": 12,
                        "range": range(4, 0), "selectionRange": range(4, 0),
                    },
                ],
            },
        ]);
        let rope = ascii();

        let symbols = in_document(result, Path::new("/w/a.rs"), rope.slice(..));

        assert_eq!(
            symbols.iter().map(|symbol| symbol.name.as_str()).collect::<Vec<_>>(),
            ["first", "parent", "good_child"],
            "a bad node costs itself, and a bad child does not cost its parent"
        );
    }

    #[test]
    fn a_document_column_is_converted_against_the_file() {
        let rope = Rope::from_str("let 🦀_count = 1;\n");
        // "let " is four units and the crab is two, so the underscore is unit 6 and char 5.
        let result = json!([
            { "name": "_count", "kind": 13, "range": range(0, 0), "selectionRange": range(0, 6) },
        ]);

        let symbols = in_document(result, Path::new("/w/a.rs"), rope.slice(..));

        assert_eq!(symbols[0].column, 6, "the column the editor counts, not the one on the wire");
    }

    #[test]
    fn a_document_row_is_located_by_line_alone() {
        let result = json!([
            { "name": "main", "kind": 12, "range": range(9, 0), "selectionRange": range(9, 3) },
        ]);
        let rope = ascii();

        let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

        assert_eq!(symbols[0].location(), "10");
        assert_eq!(
            symbols[0].filter_text(),
            "main",
            "the name is the whole of what is worth matching"
        );
    }

    #[test]
    fn the_flat_shape_is_read_too() {
        let result = json!([{
            "name": "main",
            "kind": 12,
            "location": { "uri": "file:///w/src/main.rs", "range": range(9, 3) },
        }]);
        let rope = ascii();

        let symbols = in_document(result, Path::new("/w/src/main.rs"), rope.slice(..));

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

        let symbols = relative_to(Path::new("/w"), in_workspace(result));

        assert_eq!(symbols[0].location(), "src/inner.rs:2");
        assert_eq!(
            symbols[0].filter_text(),
            "Config src/inner.rs",
            "the file is worth matching too"
        );
    }

    #[test]
    fn a_symbol_that_will_not_say_where_it_is_is_dropped() {
        let result = json!([
            { "name": "Lazy", "kind": 23, "location": { "uri": "file:///w/a.rs" } },
            {
                "name": "Config", "kind": 23,
                "location": { "uri": "file:///w/b.rs", "range": range(1, 0) },
            },
        ]);

        let symbols = in_workspace(result);

        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "Config");
    }

    #[test]
    fn a_symbol_outside_the_filesystem_is_ignored() {
        let result = json!([
            { "name": "x", "kind": 13, "location": { "uri": "untitled:1", "range": range(0, 0) } },
        ]);

        assert!(in_workspace(result).is_empty());
    }

    #[test]
    fn a_symbol_outside_the_workspace_keeps_its_whole_path() {
        let result = json!([{
            "name": "spawn",
            "kind": 12,
            "location": { "uri": "file:///deps/tokio/lib.rs", "range": range(4, 0) },
        }]);

        let symbols = relative_to(Path::new("/w"), in_workspace(result));

        assert_eq!(symbols[0].location(), "/deps/tokio/lib.rs:5");
    }

    #[test]
    fn nothing_found_is_not_a_failure() {
        let rope = ascii();

        assert!(in_document(Value::Null, Path::new("/w/a.rs"), rope.slice(..)).is_empty());
        assert!(in_workspace(json!([])).is_empty());
    }

    #[test]
    fn an_unknown_kind_does_not_lose_the_symbol() {
        let result = json!([
            { "name": "odd", "kind": 99, "location": { "uri": "file:///w/a.rs",
              "range": range(0, 0) } },
        ]);

        let symbols = in_workspace(result);

        assert_eq!(symbols.len(), 1);
        assert_eq!(kind_label(symbols[0].kind), "");
    }
}
