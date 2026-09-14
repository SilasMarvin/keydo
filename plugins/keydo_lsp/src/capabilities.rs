//! What a server says it can do, from the `initialize` result.
//!
//! Every field is optional in the protocol and most may be either `true` or an options object,
//! so "does it do this" is really "is it present and not `false`". Asking a server for
//! something it never offered is how a client gets an error back for a feature the user thinks
//! is broken, so the answer is kept and checked rather than assumed.

use std::path::PathBuf;

use keydo_core::event::KeydoEvent;
use serde::Deserialize;
use serde_json::Value;

/// How the server wants document changes sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sync {
    /// The server does not want to be told about changes at all.
    None,
    /// Whole document on every change.
    #[default]
    Full,
    /// Only what changed. We do not send this yet; a server asking for it gets full text,
    /// which is always a legal `contentChanges` entry.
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
            // 1 is full, and anything unrecognised is treated as full: sending a document the
            // server did not want is wasteful, but never telling it is a correctness bug.
            _ => Self::Full,
        }
    }
}

/// The subset of `ServerCapabilities` this client acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub sync: Sync,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub document_formatting: bool,
    pub rename: bool,
    pub code_action: bool,
    pub completion: bool,
    pub inlay_hint: bool,
    pub signature_help: bool,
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
            sync: Sync::Full,
            hover: false,
            definition: false,
            references: false,
            document_formatting: false,
            rename: false,
            code_action: false,
            completion: false,
            inlay_hint: false,
            signature_help: false,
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
            sync: Sync::from_wire(capabilities.get("textDocumentSync")),
            hover: offered(capabilities, "hoverProvider"),
            definition: offered(capabilities, "definitionProvider"),
            references: offered(capabilities, "referencesProvider"),
            document_formatting: offered(capabilities, "documentFormattingProvider"),
            rename: offered(capabilities, "renameProvider"),
            code_action: offered(capabilities, "codeActionProvider"),
            completion: offered(capabilities, "completionProvider"),
            inlay_hint: offered(capabilities, "inlayHintProvider"),
            signature_help: offered(capabilities, "signatureHelpProvider"),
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Feature {
    Hover,
    Definition,
    References,
    Formatting,
    Rename,
    CodeAction,
    Completion,
    InlayHint,
    SignatureHelp,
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
            Self::Completion => capabilities.completion,
            Self::InlayHint => capabilities.inlay_hint,
            Self::SignatureHelp => capabilities.signature_help,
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
            Self::Completion => "completion",
            Self::InlayHint => "inlay hints",
            Self::SignatureHelp => "signature help",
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
        assert_eq!(capabilities.sync, Sync::Full, "a silent server is still told about changes");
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

    #[test]
    fn a_capability_explicitly_refused_is_not_offered() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "hoverProvider": false, "definitionProvider": null }
        }));

        assert!(!capabilities.hover);
        assert!(!capabilities.definition);
    }

    #[test]
    fn the_sync_kind_is_read_from_either_shape() {
        let bare = Capabilities::from_initialize(&json!({
            "capabilities": { "textDocumentSync": 2 }
        }));
        assert_eq!(bare.sync, Sync::Incremental);

        let nested = Capabilities::from_initialize(&json!({
            "capabilities": { "textDocumentSync": { "change": 1, "save": true } }
        }));
        assert_eq!(nested.sync, Sync::Full);
    }

    /// Not telling a server about a change is a correctness bug; telling one that did not ask
    /// is only waste. An unrecognised kind therefore reads as full.
    #[test]
    fn an_unknown_sync_kind_is_treated_as_full() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "textDocumentSync": 99 }
        }));

        assert_eq!(capabilities.sync, Sync::Full);
    }

    #[test]
    fn a_server_can_refuse_document_sync_outright() {
        let capabilities = Capabilities::from_initialize(&json!({
            "capabilities": { "textDocumentSync": 0 }
        }));

        assert_eq!(capabilities.sync, Sync::None);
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
