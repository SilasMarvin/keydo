//! What each side says it can do.

use serde_json::Value;
use serde_json::json;

use crate::wire::uri;

/// How the server wants document changes sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sync {
    /// The server does not want to be told about changes at all.
    None,
    /// Whole document on every change.
    #[default]
    Full,
    /// Only what changed, described against the document as the server currently holds it.
    Incremental,
}

impl Sync {
    fn from_wire(value: Option<&Value>) -> Self {
        // `textDocumentSync` is either the kind directly or an object with a `change` field.
        let kind = match value {
            Some(Value::Number(kind)) => kind.as_i64(),
            Some(Value::Object(options)) => options.get("change").and_then(Value::as_i64),
            _ => None,
        };
        match kind {
            Some(0) => Self::None,
            Some(2) => Self::Incremental,
            // Unrecognised is treated as full.
            _ => Self::Full,
        }
    }
}

/// Whether the server wants to be told a document was opened or closed.
///
/// This is its own capability: a server can refuse every `didChange` and still need the
/// `didOpen` that gives it the document in the first place.
fn wants_open_close(value: Option<&Value>) -> bool {
    match value {
        // A bare sync kind implies open and close; only `None` refuses outright.
        Some(Value::Number(kind)) => kind.as_i64() != Some(0),
        // Servers that send the options object routinely leave `openClose` out and still
        // expect the notifications, so an absent key is a yes.
        Some(Value::Object(options)) => {
            options.get("openClose").and_then(Value::as_bool).unwrap_or(true)
        }
        _ => true,
    }
}

/// The subset of `ServerCapabilities` this client acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// How the server wants document changes sent.
    pub sync: Sync,
    /// The server takes `textDocument/didOpen` and `didClose`.
    pub wants_open_close: bool,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub document_formatting: bool,
    pub rename: bool,
    pub code_action: bool,
    /// Fills in the edit for one chosen action.
    pub code_action_resolve: bool,
    pub completion: bool,
    /// Answers `completionItem/resolve`, filling in what an item left out.
    pub completion_resolve: bool,
    /// The characters that mean "offer something here" — rust-analyzer's are `:`, `.`, `'`
    /// and `(`. Typing a letter offers things too; these are the ones that do it on their own.
    pub completion_triggers: Vec<String>,
    pub signature_help: bool,
    pub inlay_hint: bool,
    /// The characters that mean "a call is starting here", as the server names them.
    /// rust-analyzer's are `(`, `,` and `<`.
    pub signature_triggers: Vec<String>,
    /// Runs commands on request, the ones named in `commands` and no others.
    pub execute_command: bool,
    pub commands: Vec<String>,
    pub document_symbol: bool,
    pub workspace_symbol: bool,
    /// Serves `textDocument/diagnostic`.
    pub pull_diagnostics: bool,
    /// The namespace a server files its pulled diagnostics under, if it named one.
    pub diagnostic_identifier: Option<String>,
}

impl Default for Capabilities {
    /// A server that said nothing accepts documents and offers no features.
    fn default() -> Self {
        Self {
            sync: Sync::Full,
            wants_open_close: true,
            hover: false,
            definition: false,
            references: false,
            document_formatting: false,
            rename: false,
            code_action: false,
            code_action_resolve: false,
            completion: false,
            completion_resolve: false,
            completion_triggers: Vec::new(),
            signature_help: false,
            inlay_hint: false,
            signature_triggers: Vec::new(),
            execute_command: false,
            commands: Vec::new(),
            document_symbol: false,
            workspace_symbol: false,
            pull_diagnostics: false,
            diagnostic_identifier: None,
        }
    }
}

/// A list of strings out of a provider's options, empty when it named none.
fn strings(capabilities: &Value, provider: &str, key: &str) -> Vec<String> {
    capabilities
        .get(provider)
        .and_then(|options| options.get(key))
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// True when a capability is present and not literally `false`.
fn offered(capabilities: &Value, key: &str) -> bool {
    !matches!(capabilities.get(key), None | Some(Value::Null) | Some(Value::Bool(false)))
}

impl Capabilities {
    /// Reads the `capabilities` object out of an `initialize` result.
    pub fn from_initialize(result: &Value) -> Self {
        let Some(capabilities) = result.get("capabilities") else {
            return Self::default();
        };
        Self {
            sync: Sync::from_wire(capabilities.get("textDocumentSync")),
            wants_open_close: wants_open_close(capabilities.get("textDocumentSync")),
            hover: offered(capabilities, "hoverProvider"),
            definition: offered(capabilities, "definitionProvider"),
            references: offered(capabilities, "referencesProvider"),
            document_formatting: offered(capabilities, "documentFormattingProvider"),
            rename: offered(capabilities, "renameProvider"),
            code_action: offered(capabilities, "codeActionProvider"),
            // Only stated inside the options object.
            code_action_resolve: capabilities
                .get("codeActionProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            completion: offered(capabilities, "completionProvider"),
            completion_resolve: capabilities
                .get("completionProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            completion_triggers: strings(capabilities, "completionProvider", "triggerCharacters"),
            signature_help: offered(capabilities, "signatureHelpProvider"),
            inlay_hint: offered(capabilities, "inlayHintProvider"),
            signature_triggers: strings(capabilities, "signatureHelpProvider", "triggerCharacters"),
            execute_command: offered(capabilities, "executeCommandProvider"),
            commands: strings(capabilities, "executeCommandProvider", "commands"),
            document_symbol: offered(capabilities, "documentSymbolProvider"),
            workspace_symbol: offered(capabilities, "workspaceSymbolProvider"),
            pull_diagnostics: offered(capabilities, "diagnosticProvider"),
            diagnostic_identifier: capabilities
                .get("diagnosticProvider")
                .and_then(|provider| provider.get("identifier"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// Spells `Feature` and `Feature::ALL` from one list, so the roster cannot fall behind.
macro_rules! features {
    ($($variant:ident),+ $(,)?) => {
        /// A feature this client asks servers for.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Feature {
            $($variant),+
        }

        impl Feature {
            /// Every feature, so whatever walks them all sees a newly added one.
            #[allow(dead_code, reason = "the roster the tests walk, so no feature goes unchecked")]
            pub const ALL: &[Self] = &[$(Self::$variant),+];
        }
    };
}

features![
    Hover,
    Definition,
    References,
    Formatting,
    Rename,
    CodeAction,
    DocumentSymbol,
    WorkspaceSymbol,
    SignatureHelp,
    Completion,
    InlayHint,
    ExecuteCommand,
];

impl Feature {
    pub fn offered_by(self, capabilities: &Capabilities) -> bool {
        match self {
            Self::Hover => capabilities.hover,
            Self::Definition => capabilities.definition,
            Self::References => capabilities.references,
            Self::Formatting => capabilities.document_formatting,
            Self::Rename => capabilities.rename,
            Self::CodeAction => capabilities.code_action,
            Self::DocumentSymbol => capabilities.document_symbol,
            Self::WorkspaceSymbol => capabilities.workspace_symbol,
            Self::SignatureHelp => capabilities.signature_help,
            Self::Completion => capabilities.completion,
            Self::InlayHint => capabilities.inlay_hint,
            Self::ExecuteCommand => capabilities.execute_command,
        }
    }

    /// The one request that asks for this feature.
    pub fn method(self) -> &'static str {
        match self {
            Self::Hover => "textDocument/hover",
            Self::Definition => "textDocument/definition",
            Self::References => "textDocument/references",
            Self::Formatting => "textDocument/formatting",
            Self::Rename => "textDocument/rename",
            Self::CodeAction => "textDocument/codeAction",
            Self::DocumentSymbol => "textDocument/documentSymbol",
            Self::WorkspaceSymbol => "workspace/symbol",
            Self::SignatureHelp => "textDocument/signatureHelp",
            Self::Completion => "textDocument/completion",
            Self::InlayHint => "textDocument/inlayHint",
            Self::ExecuteCommand => "workspace/executeCommand",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Definition => "goto definition",
            Self::References => "find references",
            Self::Formatting => "formatting",
            Self::Rename => "rename",
            Self::CodeAction => "code actions",
            Self::DocumentSymbol => "document symbols",
            Self::WorkspaceSymbol => "workspace symbols",
            Self::SignatureHelp => "signature help",
            Self::Completion => "completion",
            Self::InlayHint => "inlay hints",
            Self::ExecuteCommand => "running its own commands",
        }
    }
}

/// What this client tells a server it can do, in the `initialize` request.
pub fn client(root: &std::path::Path, initialization_options: Option<Value>) -> Value {
    let mut params = json!({
        "processId": std::process::id(),
        "rootUri": uri::from_path(root),
        "capabilities": {
            "workspace": {
                "diagnostics": { "refreshSupport": true },
                "inlayHint": { "refreshSupport": true },
                "symbol": { "dynamicRegistration": false },
                "applyEdit": true,
                "executeCommand": { "dynamicRegistration": false },
                "didChangeWatchedFiles": {
                    "dynamicRegistration": true,
                    "relativePatternSupport": true,
                },
                "workspaceEdit": {
                    "documentChanges": true,
                    "resourceOperations": ["create", "rename", "delete"],
                },
            },
            "window": { "workDoneProgress": true },
            "textDocument": {
                "synchronization": { "didSave": true },
                // The panel does not render markdown.
                "hover": { "contentFormat": ["plaintext"] },
                "diagnostic": { "dynamicRegistration": false },
                "rename": { "dynamicRegistration": false, "prepareSupport": false },
                "codeAction": {
                    "dynamicRegistration": false,
                    "codeActionLiteralSupport": {
                        "codeActionKind": {
                            "valueSet": [
                                "",
                                "quickfix",
                                "refactor",
                                "refactor.extract",
                                "refactor.inline",
                                "refactor.rewrite",
                                "source",
                                "source.organizeImports",
                            ],
                        },
                    },
                    "dataSupport": true,
                    "resolveSupport": { "properties": ["edit"] },
                },
                "documentSymbol": {
                    "dynamicRegistration": false,
                    "hierarchicalDocumentSymbolSupport": true,
                },
                // `labelOffsetSupport` gets the active parameter as a span rather than as text
                // to find in the signature; `activeParameterSupport` lets a signature name its
                // own active parameter, so two overloads need not agree on the numbering.
                "signatureHelp": {
                    "dynamicRegistration": false,
                    "signatureInformation": {
                        "documentationFormat": ["plaintext"],
                        "parameterInformation": { "labelOffsetSupport": true },
                        "activeParameterSupport": true,
                    },
                },
                // `resolveProvider` is not asked for: a hint is a few characters, and a round trip
                // per hint to learn what it says would cost more than saying it.
                "inlayHint": { "dynamicRegistration": false },
                // `snippetSupport` is not claimed: nothing here jumps between a snippet's holes.
                "completion": {
                    "dynamicRegistration": false,
                    // The `use` line an auto-import brings is fetched on accept; rust-analyzer
                    // offers names from outside the file's imports only to a client that can.
                    // `documentation` is not shown yet; claiming it is what makes rust-analyzer
                    // say it resolves items at all. `detail` is not claimed: the list shows it.
                    "completionItem": {
                        "snippetSupport": false,
                        "resolveSupport": { "properties": ["additionalTextEdits", "documentation"] },
                    },
                    "contextSupport": false,
                },
                "definition": { "dynamicRegistration": false },
                "references": { "dynamicRegistration": false },
                "formatting": { "dynamicRegistration": false },
            },
            // rust-analyzer's experimental "done loading" notification.
            "experimental": { "serverStatusNotification": true },
        },
        "clientInfo": { "name": "keydo" },
    });
    if let Some(options) = initialization_options {
        params["initializationOptions"] = options;
    }
    params
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// What a wiring table says about `feature`, or a failure naming the feature it left out.
    fn keyed(wiring: &[(Feature, &'static str)], feature: Feature) -> &'static str {
        wiring
            .iter()
            .find_map(|(listed, key)| (*listed == feature).then_some(*key))
            .unwrap_or_else(|| panic!("{} is missing from this table", feature.label()))
    }

    /// The capabilities a server sent under `textDocumentSync`.
    fn sync(value: Value) -> Capabilities {
        Capabilities::from_initialize(&json!({ "capabilities": { "textDocumentSync": value } }))
    }

    #[test]
    fn a_server_that_says_nothing_offers_nothing_but_still_takes_documents() {
        let capabilities = Capabilities::from_initialize(&json!({}));

        assert_eq!(capabilities, Capabilities::default());
        assert_eq!(capabilities.sync, Sync::Full, "a silent server is still sent its documents");
        assert!(!capabilities.hover);
    }

    #[test]
    fn the_namespace_a_server_files_pulled_diagnostics_under_is_read() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": {
                "diagnosticProvider": {
                    "identifier": "rust-analyzer",
                    "interFileDependencies": true,
                    "workspaceDiagnostics": false,
                },
            }
        }));

        assert!(capabilities.pull_diagnostics);
        assert_eq!(capabilities.diagnostic_identifier.as_deref(), Some("rust-analyzer"));
    }

    #[test]
    fn a_server_that_names_no_namespace_still_serves_diagnostics() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "diagnosticProvider": { "workspaceDiagnostics": false } }
        }));

        assert!(capabilities.pull_diagnostics);
        assert_eq!(capabilities.diagnostic_identifier, None);
    }

    #[test]
    fn a_capability_counts_as_offered_whether_it_is_true_or_an_options_object() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": {
                "hoverProvider": true,
                "renameProvider": { "prepareProvider": true },
            }
        }));

        assert!(capabilities.hover);
        assert!(capabilities.rename);
    }

    #[test]
    fn whether_a_server_resolves_code_actions_is_read_from_the_options_object() {
        let resolves = Capabilities::from_initialize(&json!({
            "capabilities": { "codeActionProvider": { "resolveProvider": true } }
        }));
        assert!(resolves.code_action && resolves.code_action_resolve);

        for bare in [json!(true), json!({ "codeActionKinds": ["quickfix"] })] {
            let read = Capabilities::from_initialize(&json!({
                "capabilities": { "codeActionProvider": bare }
            }));
            assert!(read.code_action, "{bare} still offers code actions");
            assert!(!read.code_action_resolve, "{bare} says nothing about resolving");
        }
    }

    #[test]
    fn whether_a_server_resolves_completion_items_is_read_from_the_options_object() {
        let resolves = Capabilities::from_initialize(&json!({
            "capabilities": { "completionProvider": { "resolveProvider": true } }
        }));
        assert!(resolves.completion && resolves.completion_resolve);

        let bare = Capabilities::from_initialize(&json!({
            "capabilities": { "completionProvider": { "triggerCharacters": ["."] } }
        }));
        assert!(bare.completion && !bare.completion_resolve);
    }

    #[test]
    fn the_client_says_it_fetches_an_items_extra_edits_on_accept() {
        let sent = client(std::path::Path::new("/work"), None);
        let resolvable = &sent["capabilities"]["textDocument"]["completion"]["completionItem"]["resolveSupport"]
            ["properties"];

        assert_eq!(resolvable, &json!(["additionalTextEdits", "documentation"]));
    }

    #[test]
    fn a_capability_explicitly_refused_is_not_offered() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "hoverProvider": false, "definitionProvider": null }
        }));

        assert!(!capabilities.hover);
        assert!(!capabilities.definition);
    }

    /// Kind `2` is the whole point of asking: a server that wants edits and is read as
    /// wanting the whole document silently loses incremental sync with every test still green.
    #[test]
    fn each_sync_kind_is_read_as_the_kind_it_is() {
        let read = |capabilities| {
            Capabilities::from_initialize(&json!({
                "capabilities": { "textDocumentSync": capabilities }
            }))
            .sync
        };

        assert_eq!(read(json!(0)), Sync::None);
        assert_eq!(read(json!(1)), Sync::Full);
        assert_eq!(read(json!(2)), Sync::Incremental);
        assert_eq!(read(json!({ "change": 2, "save": true })), Sync::Incremental);
        assert_eq!(read(json!({ "change": 0 })), Sync::None);
        // Anything unrecognised is the whole document: wasteful, where never telling the
        // server at all would be wrong.
        assert_eq!(read(json!(99)), Sync::Full);
        assert_eq!(read(json!({ "save": true })), Sync::Full, "no `change` key at all");
    }

    #[test]
    fn a_server_can_refuse_document_sync_outright() {
        let refused = sync(json!(0));

        assert_eq!(refused.sync, Sync::None);
        assert!(!refused.wants_open_close, "a bare 0 refuses the open and close too");
    }

    #[test]
    fn each_half_of_document_sync_can_be_refused_without_the_other() {
        let no_changes = sync(json!({ "change": 0 }));
        assert_eq!(no_changes.sync, Sync::None);
        assert!(no_changes.wants_open_close, "refusing changes still leaves it wanting didOpen");

        let no_open_close = sync(json!({ "openClose": false, "change": 2 }));
        assert!(!no_open_close.wants_open_close);
        assert_eq!(no_open_close.sync, Sync::Incremental, "refusing didOpen still leaves changes");

        assert!(!sync(json!({ "openClose": false })).wants_open_close, "with no change kind too");
    }

    #[test]
    fn every_feature_reads_its_own_capability_and_only_that_one() {
        let wiring = [
            (Feature::Hover, "hoverProvider"),
            (Feature::Definition, "definitionProvider"),
            (Feature::References, "referencesProvider"),
            (Feature::Formatting, "documentFormattingProvider"),
            (Feature::Rename, "renameProvider"),
            (Feature::CodeAction, "codeActionProvider"),
            (Feature::DocumentSymbol, "documentSymbolProvider"),
            (Feature::WorkspaceSymbol, "workspaceSymbolProvider"),
            (Feature::SignatureHelp, "signatureHelpProvider"),
            (Feature::Completion, "completionProvider"),
            (Feature::InlayHint, "inlayHintProvider"),
            (Feature::ExecuteCommand, "executeCommandProvider"),
        ];

        assert_eq!(wiring.len(), Feature::ALL.len(), "every feature belongs in this table");

        for &feature in Feature::ALL {
            let key = keyed(&wiring, feature);
            let only = Capabilities::from_initialize(&json!({
                "capabilities": { key: true }
            }));
            for &other in Feature::ALL {
                assert_eq!(
                    other.offered_by(&only),
                    other == feature,
                    "{key} offered, {} asked",
                    other.label()
                );
            }
        }
    }

    #[test]
    fn every_feature_asks_for_itself() {
        let wiring = [
            (Feature::Hover, "textDocument/hover"),
            (Feature::Definition, "textDocument/definition"),
            (Feature::References, "textDocument/references"),
            (Feature::Formatting, "textDocument/formatting"),
            (Feature::Rename, "textDocument/rename"),
            (Feature::CodeAction, "textDocument/codeAction"),
            (Feature::DocumentSymbol, "textDocument/documentSymbol"),
            (Feature::WorkspaceSymbol, "workspace/symbol"),
            (Feature::SignatureHelp, "textDocument/signatureHelp"),
            (Feature::Completion, "textDocument/completion"),
            (Feature::InlayHint, "textDocument/inlayHint"),
            (Feature::ExecuteCommand, "workspace/executeCommand"),
        ];

        assert_eq!(wiring.len(), Feature::ALL.len(), "every feature belongs in this table");

        for &feature in Feature::ALL {
            let method = keyed(&wiring, feature);
            assert_eq!(feature.method(), method, "{} asks the wrong thing", feature.label());
            // Two features sharing a method would land one's answer under the other's request.
            let sharing: Vec<&str> = Feature::ALL
                .iter()
                .filter(|other| **other != feature && other.method() == feature.method())
                .map(|other| other.label())
                .collect();
            assert!(sharing.is_empty(), "{} shares {method} with {sharing:?}", feature.label());
        }
    }
}
