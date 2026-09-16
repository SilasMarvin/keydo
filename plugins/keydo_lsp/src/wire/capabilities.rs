//! What each side says it can do. [`Capabilities`] reads the server's `initialize` result;
//! [`client`] writes ours.
//!
//! Most of a server's fields are optional and may be either `true` or an options object, so
//! "offered" means present and not `false`.

use std::path::PathBuf;

use keydo_core::event::KeydoEvent;
use serde_json::Value;
use serde_json::json;

use crate::wire::uri;

/// Whether the server wants to be told about document changes.
///
/// `textDocumentSync` is the sync kind directly or an object with a `change` field; kind `0`
/// is the only refusal.
fn wants_changes(value: Option<&Value>) -> bool {
    let kind = match value {
        Some(Value::Number(kind)) => kind.as_i64(),
        Some(Value::Object(options)) => options.get("change").and_then(Value::as_i64),
        _ => None,
    };
    kind != Some(0)
}

/// The subset of `ServerCapabilities` this client acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// The server takes `textDocument/did*` notifications.
    pub wants_changes: bool,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub document_formatting: bool,
    pub rename: bool,
    pub code_action: bool,
    /// Fills in the edit for one chosen action, so the list can be asked for without them.
    pub code_action_resolve: bool,
    pub document_symbol: bool,
    pub workspace_symbol: bool,
    /// Serves `textDocument/diagnostic`, so diagnostics can be asked for rather than waited on.
    pub pull_diagnostics: bool,
    /// The namespace a server files its pulled diagnostics under, if it named one.
    ///
    /// A server may answer on both channels, and this keeps the two sets apart.
    pub diagnostic_identifier: Option<String>,
}

impl Default for Capabilities {
    /// A server that said nothing accepts documents and offers no features.
    fn default() -> Self {
        Self {
            wants_changes: true,
            hover: false,
            definition: false,
            references: false,
            document_formatting: false,
            rename: false,
            code_action: false,
            code_action_resolve: false,
            document_symbol: false,
            workspace_symbol: false,
            pull_diagnostics: false,
            diagnostic_identifier: None,
        }
    }
}

/// True when a capability is present and not literally `false`. Most are `true | {options}`.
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
            wants_changes: wants_changes(capabilities.get("textDocumentSync")),
            hover: offered(capabilities, "hoverProvider"),
            definition: offered(capabilities, "definitionProvider"),
            references: offered(capabilities, "referencesProvider"),
            document_formatting: offered(capabilities, "documentFormattingProvider"),
            rename: offered(capabilities, "renameProvider"),
            code_action: offered(capabilities, "codeActionProvider"),
            // Only stated inside the options object; a bare `true` defaults to no.
            code_action_resolve: capabilities
                .get("codeActionProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            document_symbol: offered(capabilities, "documentSymbolProvider"),
            workspace_symbol: offered(capabilities, "workspaceSymbolProvider"),
            pull_diagnostics: offered(capabilities, "diagnosticProvider"),
            // The same key for options and for registration options.
            diagnostic_identifier: capabilities
                .get("diagnosticProvider")
                .and_then(|provider| provider.get("identifier"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// A feature this client asks servers for, named so a refusal can say which was refused.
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
        }
    }
}

/// A server finished its handshake and said what it can do.
pub struct ServerCapabilities;

impl KeydoEvent for ServerCapabilities {
    type Scope = keydo_core::event::Global;
    type Payload = LearnedCapabilities;
}

pub struct LearnedCapabilities {
    pub server: String,
    pub root: PathBuf,
    pub capabilities: Capabilities,
}

/// What this client tells a server it can do, in the `initialize` request.
///
/// The mirror of [`Capabilities`], which reads what the server answers: a feature declared
/// here and not read there is one nothing will act on.
pub fn client(root: &std::path::Path, initialization_options: Option<Value>) -> Value {
    let mut params = json!({
        "processId": std::process::id(),
        "rootUri": uri::from_path(root),
        "capabilities": {
            "workspace": {
                // Lets a server say "ask me again".
                "diagnostics": { "refreshSupport": true },
                "symbol": { "dynamicRegistration": false },
                // A server refuses the whole rename if the client cannot do file
                // operations.
                "workspaceEdit": {
                    "documentChanges": true,
                    "resourceOperations": ["create", "rename", "delete"],
                },
            },
            // Without this rust-analyzer says nothing while it loads.
            "window": { "workDoneProgress": true },
            "textDocument": {
                "synchronization": { "didSave": true },
                // The panel does not render markdown.
                "hover": { "contentFormat": ["plaintext"] },
                // Asking for diagnostics rather than waiting to be told.
                "diagnostic": { "dynamicRegistration": false },
                // `prepareSupport` is false: the name under the cursor is read from the
                // buffer.
                "rename": { "dynamicRegistration": false, "prepareSupport": false },
                // Without `codeActionLiteralSupport` a server may answer with `Command`s
                // instead of edits; `resolveSupport` needs `dataSupport` to name the action.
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
                // The tree rather than the flat list; a server may only have the flat one.
                "documentSymbol": {
                    "dynamicRegistration": false,
                    "hierarchicalDocumentSymbolSupport": true,
                },
                "definition": { "dynamicRegistration": false },
                "references": { "dynamicRegistration": false },
                "formatting": { "dynamicRegistration": false },
            },
            // rust-analyzer's own "done loading, ask me anything".
            "experimental": { "serverStatusNotification": true },
        },
        "clientInfo": { "name": "keydo" },
    });
    // Absent rather than null when the user configured nothing.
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
        assert!(capabilities.wants_changes, "a silent server is still told about changes");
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

    /// An absent identifier means the pulled set shares the namespace of the pushed set.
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

    #[test]
    fn every_sync_kind_but_a_refusal_means_the_server_is_told_about_changes() {
        for capabilities in [json!(1), json!(2), json!(99), json!({ "change": 1, "save": true })] {
            let read = Capabilities::from_initialize(&json!({
                "capabilities": { "textDocumentSync": capabilities }
            }));
            assert!(read.wants_changes, "{capabilities} is not a refusal");
        }
    }

    #[test]
    fn a_server_can_refuse_document_sync_outright() {
        for capabilities in [json!(0), json!({ "change": 0 })] {
            let read = Capabilities::from_initialize(&json!({
                "capabilities": { "textDocumentSync": capabilities }
            }));
            assert!(!read.wants_changes, "{capabilities} is a refusal");
        }
    }

    /// Each feature reads the field it is named for, and no other: wired to the wrong one, a
    /// server offering nothing else would still look able to do it.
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
