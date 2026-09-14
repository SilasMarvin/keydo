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

/// The subset of `ServerCapabilities` this client acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// How the server wants document changes sent.
    pub sync: Sync,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub document_formatting: bool,
    pub rename: bool,
    pub code_action: bool,
    /// Fills in the edit for one chosen action.
    pub code_action_resolve: bool,
    pub completion: bool,
    /// The characters that mean "offer something here" — rust-analyzer's are `:`, `.`, `'`
    /// and `(`. Typing a letter offers things too; these are the ones that do it on their own.
    pub completion_triggers: Vec<String>,
    pub signature_help: bool,
    pub inlay_hint: bool,
    /// The characters that mean "a call is starting here", as the server names them.
    /// rust-analyzer's are `(`, `,` and `<`.
    pub signature_triggers: Vec<String>,
    /// Runs commands on request. The names it will answer to are its own; asking for one it
    /// never listed is how a client gets an error back for something it made up.
    pub execute_command: bool,
    pub commands: Vec<String>,
    /// Lists what is in one file.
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
            hover: false,
            definition: false,
            references: false,
            document_formatting: false,
            rename: false,
            code_action: false,
            code_action_resolve: false,
            completion: false,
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

/// A feature this client asks servers for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Hover,
    Definition,
    References,
    Formatting,
    Rename,
    CodeAction,
    DocumentSymbol,
    WorkspaceSymbol,
    SignatureHelp,
    InlayHint,
    ExecuteCommand,
    Completion,
}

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
            Self::InlayHint => capabilities.inlay_hint,
            Self::ExecuteCommand => capabilities.execute_command,
            Self::Completion => capabilities.completion,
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
            Self::InlayHint => "inlay hints",
            Self::Completion => "completion",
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
                "symbol": { "dynamicRegistration": false },
                "applyEdit": true,
                "executeCommand": { "dynamicRegistration": false },
                // A server refuses the whole rename if the client cannot do file
                // operations.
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
                // Types and parameter names the file does not say. `resolveProvider` is not
                // asked for: a hint is a few characters, and a round trip per hint to learn
                // what it says would cost more than saying it.
                "inlayHint": { "dynamicRegistration": false },
                // What could go where the cursor is. `snippetSupport` is not claimed: nothing
                // here jumps between a snippet's holes, and a server told otherwise sends
                // templates it would have simplified.
                "completion": {
                    "dynamicRegistration": false,
                    "completionItem": { "snippetSupport": false },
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
        for capabilities in [json!(0), json!({ "change": 0 })] {
            let read = Capabilities::from_initialize(&json!({
                "capabilities": { "textDocumentSync": capabilities }
            }));
            assert_eq!(read.sync, Sync::None, "{capabilities} is a refusal");
        }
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
        ];

        for (feature, key) in wiring {
            let only = Capabilities::from_initialize(&json!({
                "capabilities": { key: true }
            }));
            for (other, other_key) in wiring {
                assert_eq!(
                    other.offered_by(&only),
                    other == feature,
                    "{other_key} offered, {} asked",
                    other.label()
                );
            }
        }
    }
}
