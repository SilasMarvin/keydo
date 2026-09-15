//! What a server says it can do, from the `initialize` result.
//!
//! Every field is optional in the protocol and most may be either `true` or an options object,
//! so "does it do this" is really "is it present and not `false`". Asking a server for
//! something it never offered is how a client gets an error back for a feature the user thinks
//! is broken, so the answer is kept and checked rather than assumed.

use std::path::PathBuf;

use keydo_core::event::KeydoEvent;
use serde_json::Value;

/// Whether the server wants to be told about document changes.
///
/// `textDocumentSync` is either the kind directly or an object with a `change` field, and kind
/// `0` is the one refusal. Every other kind — including one this client does not recognise —
/// reads as yes: sending a document the server did not want is wasteful, but never telling it
/// is a correctness bug. A server asking for incremental changes gets full text, which is
/// always a legal `contentChanges` entry.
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
    /// Lists what is in one file.
    pub document_symbol: bool,
    /// Searches the whole project for a symbol by name.
    pub workspace_symbol: bool,
    /// Serves `textDocument/diagnostic`, so diagnostics can be asked for rather than waited on.
    pub pull_diagnostics: bool,
    /// The namespace a server files its pulled diagnostics under, if it named one.
    ///
    /// A server may answer on both channels at once with different things: rust-analyzer
    /// pushes what `cargo check` found and serves its own analysis on request. This is what
    /// keeps the two apart, so neither set clears the other.
    pub diagnostic_identifier: Option<String>,
}

impl Default for Capabilities {
    /// What to assume about a server that answered `initialize` without saying anything: it
    /// accepts documents, and offers no features.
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
            // Only ever stated inside the options object; a bare `true` says nothing, which
            // the protocol's own default reads as no.
            code_action_resolve: capabilities
                .get("codeActionProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            document_symbol: offered(capabilities, "documentSymbolProvider"),
            workspace_symbol: offered(capabilities, "workspaceSymbolProvider"),
            pull_diagnostics: offered(capabilities, "diagnosticProvider"),
            // The same key whether the server answered with options or with registration
            // options: the latter is the former plus a document selector.
            diagnostic_identifier: capabilities
                .get("diagnosticProvider")
                .and_then(|provider| provider.get("identifier"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// Named so a failure reads as the feature that was refused rather than a bare `false`.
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

    /// The namespace that keeps a server's two channels apart. rust-analyzer answers with
    /// exactly this, and without reading it its pulled analysis and its pushed `cargo check`
    /// output would keep clearing each other.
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

    /// The identifier is optional, and a server serving diagnostics without one still serves
    /// them. Its pulled set is then the same namespace as its pushed set, which is what the
    /// protocol says an absent identifier means.
    #[test]
    fn a_server_that_names_no_namespace_still_serves_diagnostics() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "diagnosticProvider": { "workspaceDiagnostics": false } }
        }));

        assert!(capabilities.pull_diagnostics);
        assert_eq!(capabilities.diagnostic_identifier, None);
    }

    /// Most capabilities are `true` or an options object, and both mean yes.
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

    /// A server that offers code actions may or may not fill their edits in on request, and
    /// sending `codeAction/resolve` to one that does not is a round trip to an error.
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

    /// The kind arrives either bare or inside an options object, and not telling a server
    /// about a change is a correctness bug — so anything but an outright `0` reads as yes.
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

    #[test]
    fn a_refused_feature_names_itself() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "hoverProvider": true }
        }));

        assert!(Feature::Hover.offered_by(&capabilities));
        assert!(!Feature::Definition.offered_by(&capabilities));
        assert_eq!(Feature::Definition.label(), "goto definition");
    }
}
