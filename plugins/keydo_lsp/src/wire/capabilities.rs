//! What each side says it can do.

use std::path::Path;

use gen_lsp_types::ClientCapabilities;
use gen_lsp_types::ClientCodeActionKindOptions;
use gen_lsp_types::ClientCodeActionLiteralOptions;
use gen_lsp_types::ClientCodeActionResolveOptions;
use gen_lsp_types::ClientCompletionItemInsertTextModeOptions;
use gen_lsp_types::ClientCompletionItemOptions;
use gen_lsp_types::ClientCompletionItemResolveOptions;
use gen_lsp_types::ClientDiagnosticsTagOptions;
use gen_lsp_types::ClientInfo;
use gen_lsp_types::ClientSemanticTokensRequestFullDelta;
use gen_lsp_types::ClientSemanticTokensRequestOptions;
use gen_lsp_types::ClientSemanticTokensRequestOptionsFull;
use gen_lsp_types::ClientSemanticTokensRequestOptionsRange;
use gen_lsp_types::ClientSignatureInformationOptions;
use gen_lsp_types::ClientSignatureParameterInformationOptions;
use gen_lsp_types::CodeActionClientCapabilities;
use gen_lsp_types::CodeActionKind;
use gen_lsp_types::CodeActionProvider;
use gen_lsp_types::CodeActionRequest;
use gen_lsp_types::CompletionClientCapabilities;
use gen_lsp_types::CompletionRequest;
use gen_lsp_types::DeclarationClientCapabilities;
use gen_lsp_types::DeclarationProvider;
use gen_lsp_types::DeclarationRequest;
use gen_lsp_types::DefinitionClientCapabilities;
use gen_lsp_types::DefinitionProvider;
use gen_lsp_types::DefinitionRequest;
use gen_lsp_types::DiagnosticClientCapabilities;
use gen_lsp_types::DiagnosticProvider;
use gen_lsp_types::DiagnosticTag;
use gen_lsp_types::DiagnosticWorkspaceClientCapabilities;
use gen_lsp_types::DiagnosticsCapabilities;
use gen_lsp_types::DidChangeConfigurationClientCapabilities;
use gen_lsp_types::DidChangeWatchedFilesClientCapabilities;
use gen_lsp_types::DocumentFormattingClientCapabilities;
use gen_lsp_types::DocumentFormattingProvider;
use gen_lsp_types::DocumentFormattingRequest;
use gen_lsp_types::DocumentSymbolClientCapabilities;
use gen_lsp_types::DocumentSymbolProvider;
use gen_lsp_types::DocumentSymbolRequest;
use gen_lsp_types::ExecuteCommandClientCapabilities;
use gen_lsp_types::ExecuteCommandRequest;
use gen_lsp_types::Full;
use gen_lsp_types::HoverClientCapabilities;
use gen_lsp_types::HoverProvider;
use gen_lsp_types::HoverRequest;
use gen_lsp_types::ImplementationClientCapabilities;
use gen_lsp_types::ImplementationProvider;
use gen_lsp_types::ImplementationRequest;
use gen_lsp_types::InitializeParams;
use gen_lsp_types::InlayHintClientCapabilities;
use gen_lsp_types::InlayHintProvider;
use gen_lsp_types::InlayHintRequest;
use gen_lsp_types::InlayHintWorkspaceClientCapabilities;
use gen_lsp_types::InsertTextMode;
use gen_lsp_types::MarkupKind;
use gen_lsp_types::PublishDiagnosticsClientCapabilities;
use gen_lsp_types::ReferenceClientCapabilities;
use gen_lsp_types::ReferencesProvider;
use gen_lsp_types::ReferencesRequest;
use gen_lsp_types::RenameClientCapabilities;
use gen_lsp_types::RenameProvider;
use gen_lsp_types::RenameRequest;
use gen_lsp_types::Request;
use gen_lsp_types::ResourceOperationKind;
use gen_lsp_types::SemanticTokensClientCapabilities;
use gen_lsp_types::SemanticTokensLegend;
use gen_lsp_types::SemanticTokensOptionsRange;
use gen_lsp_types::SemanticTokensProvider;
use gen_lsp_types::SemanticTokensRequest;
use gen_lsp_types::SemanticTokensWorkspaceClientCapabilities;
use gen_lsp_types::ServerCapabilities;
use gen_lsp_types::SignatureHelpClientCapabilities;
use gen_lsp_types::SignatureHelpRequest;
use gen_lsp_types::TextDocumentClientCapabilities;
use gen_lsp_types::TextDocumentSync;
use gen_lsp_types::TextDocumentSyncClientCapabilities;
use gen_lsp_types::TextDocumentSyncKind;
use gen_lsp_types::TokenFormat;
use gen_lsp_types::TypeDefinitionClientCapabilities;
use gen_lsp_types::TypeDefinitionProvider;
use gen_lsp_types::TypeDefinitionRequest;
use gen_lsp_types::Uri;
use gen_lsp_types::WindowClientCapabilities;
use gen_lsp_types::WorkspaceClientCapabilities;
use gen_lsp_types::WorkspaceEditClientCapabilities;
use gen_lsp_types::WorkspaceSymbolClientCapabilities;
use gen_lsp_types::WorkspaceSymbolProvider;
use gen_lsp_types::WorkspaceSymbolRequest;
use serde_json::Value;
use serde_json::json;

use crate::wire::decode;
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
    fn of(kind: &TextDocumentSyncKind) -> Self {
        match kind {
            TextDocumentSyncKind::None => Self::None,
            TextDocumentSyncKind::Incremental => Self::Incremental,
            // Unrecognised is treated as full.
            TextDocumentSyncKind::Full | TextDocumentSyncKind::Custom(_) => Self::Full,
        }
    }
}

/// How the server wants changes sent, and whether it takes `didOpen` and `didClose` at all.
fn document_sync(sync: Option<&TextDocumentSync>) -> (Sync, bool) {
    match sync {
        None => (Sync::Full, true),
        // A bare sync kind implies open and close; only `None` refuses outright.
        Some(TextDocumentSync::Kind(kind)) => (Sync::of(kind), *kind != TextDocumentSyncKind::None),
        // Servers routinely leave `openClose` out and still expect the notifications.
        Some(TextDocumentSync::Options(options)) => (
            options.change.as_ref().map_or(Sync::Full, Sync::of),
            options.open_close.unwrap_or(true),
        ),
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
    pub declaration: bool,
    pub type_definition: bool,
    pub implementation: bool,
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
    pub semantic_tokens: Option<TokensOffer>,
}

/// How a server answers for a whole document's semantic tokens, in the terms of its legend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokensOffer {
    pub legend: SemanticTokensLegend,
    pub request: TokensRequest,
}

/// Which request a whole document's semantic tokens are asked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokensRequest {
    /// `full`, and `full/delta` against its last answer if `delta`.
    Full { delta: bool },
    /// `range`, over the whole document, from a server that answers no other.
    Range,
}

/// The token types and modifiers a client tells a server it reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenNames {
    pub types: Vec<String>,
    pub modifiers: Vec<String>,
}

impl Default for Capabilities {
    /// A server that said nothing accepts documents and offers no features.
    fn default() -> Self {
        Self {
            sync: Sync::Full,
            wants_open_close: true,
            hover: false,
            definition: false,
            declaration: false,
            type_definition: false,
            implementation: false,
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
            semantic_tokens: None,
        }
    }
}

/// Whether a provider is present and not literally `false`.
macro_rules! offered {
    ($provider:expr, $either:ident) => {
        !matches!($provider, None | Some($either::Bool(false)))
    };
}

impl Capabilities {
    /// Reads the `capabilities` object out of an `initialize` result, leaving out what does not
    /// read.
    pub fn from_initialize(mut result: Value) -> Self {
        let Some(capabilities) = result.get_mut("capabilities").map(Value::take) else {
            return Self::default();
        };
        Self::from_server(decode::pruned(capabilities))
    }

    fn from_server(capabilities: ServerCapabilities) -> Self {
        let (sync, wants_open_close) = document_sync(capabilities.text_document_sync.as_ref());
        let completion = capabilities.completion_provider;
        let signature_help = capabilities.signature_help_provider;
        let execute_command = capabilities.execute_command_provider;
        let semantic_tokens = capabilities.semantic_tokens_provider.and_then(|provider| {
            let options = match provider {
                SemanticTokensProvider::SemanticTokensOptions(options) => options,
                SemanticTokensProvider::SemanticTokensRegistrationOptions(options) => {
                    options.semantic_tokens_options
                }
            };
            let request = match (options.full, options.range) {
                (Some(Full::Bool(true)), _) => TokensRequest::Full { delta: false },
                (Some(Full::SemanticTokensFullDelta(full)), _) => {
                    TokensRequest::Full { delta: full.delta == Some(true) }
                }
                (
                    _,
                    Some(
                        SemanticTokensOptionsRange::Bool(true)
                        | SemanticTokensOptionsRange::Object(_),
                    ),
                ) => TokensRequest::Range,
                _ => return None,
            };
            Some(TokensOffer { legend: options.legend, request })
        });
        Self {
            sync,
            wants_open_close,
            hover: offered!(capabilities.hover_provider, HoverProvider),
            definition: offered!(capabilities.definition_provider, DefinitionProvider),
            declaration: offered!(capabilities.declaration_provider, DeclarationProvider),
            type_definition: offered!(
                capabilities.type_definition_provider,
                TypeDefinitionProvider
            ),
            implementation: offered!(capabilities.implementation_provider, ImplementationProvider),
            references: offered!(capabilities.references_provider, ReferencesProvider),
            document_formatting: offered!(
                capabilities.document_formatting_provider,
                DocumentFormattingProvider
            ),
            rename: offered!(capabilities.rename_provider, RenameProvider),
            code_action: offered!(capabilities.code_action_provider, CodeActionProvider),
            // Only stated inside the options object.
            code_action_resolve: matches!(
                capabilities.code_action_provider,
                Some(CodeActionProvider::CodeActionOptions(ref options))
                    if options.resolve_provider == Some(true)
            ),
            completion: completion.is_some(),
            completion_resolve: completion
                .as_ref()
                .is_some_and(|options| options.resolve_provider == Some(true)),
            completion_triggers: completion
                .and_then(|options| options.trigger_characters)
                .unwrap_or_default(),
            signature_help: signature_help.is_some(),
            inlay_hint: offered!(capabilities.inlay_hint_provider, InlayHintProvider),
            signature_triggers: signature_help
                .and_then(|options| options.trigger_characters)
                .unwrap_or_default(),
            execute_command: execute_command.is_some(),
            commands: execute_command.map(|options| options.commands).unwrap_or_default(),
            document_symbol: offered!(
                capabilities.document_symbol_provider,
                DocumentSymbolProvider
            ),
            workspace_symbol: offered!(
                capabilities.workspace_symbol_provider,
                WorkspaceSymbolProvider
            ),
            pull_diagnostics: capabilities.diagnostic_provider.is_some(),
            diagnostic_identifier: capabilities.diagnostic_provider.and_then(|provider| {
                match provider {
                    DiagnosticProvider::DiagnosticOptions(options) => options.identifier,
                    DiagnosticProvider::DiagnosticRegistrationOptions(options) => {
                        options.diagnostic_options.identifier
                    }
                }
            }),
            semantic_tokens,
        }
    }
}

/// Spells `Feature`, `Feature::ALL` and each feature's request from one list, so the roster
/// cannot fall behind.
macro_rules! features {
    ($($variant:ident => $request:ty),+ $(,)?) => {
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

        $(impl FeatureRequest for $request {
            const FEATURE: Feature = Feature::$variant;
        })+
    };
}

/// The one request that asks a server for a feature.
pub trait FeatureRequest: Request {
    const FEATURE: Feature;
}

features![
    Hover => HoverRequest,
    Definition => DefinitionRequest,
    Declaration => DeclarationRequest,
    TypeDefinition => TypeDefinitionRequest,
    Implementation => ImplementationRequest,
    References => ReferencesRequest,
    Formatting => DocumentFormattingRequest,
    Rename => RenameRequest,
    CodeAction => CodeActionRequest,
    DocumentSymbol => DocumentSymbolRequest,
    WorkspaceSymbol => WorkspaceSymbolRequest,
    SignatureHelp => SignatureHelpRequest,
    Completion => CompletionRequest,
    InlayHint => InlayHintRequest,
    ExecuteCommand => ExecuteCommandRequest,
    SemanticTokens => SemanticTokensRequest,
];

impl Feature {
    pub fn offered_by(self, capabilities: &Capabilities) -> bool {
        match self {
            Self::Hover => capabilities.hover,
            Self::Definition => capabilities.definition,
            Self::Declaration => capabilities.declaration,
            Self::TypeDefinition => capabilities.type_definition,
            Self::Implementation => capabilities.implementation,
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
            Self::SemanticTokens => capabilities.semantic_tokens.is_some(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Definition => "goto definition",
            Self::Declaration => "goto declaration",
            Self::TypeDefinition => "goto type definition",
            Self::Implementation => "goto implementation",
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
            Self::SemanticTokens => "semantic highlighting",
        }
    }
}

/// What this client tells a server it can do, in the `initialize` request.
pub fn client(
    root: &Path,
    initialization_options: Option<Value>,
    token_names: TokenNames,
) -> InitializeParams {
    let workspace = WorkspaceClientCapabilities {
        diagnostics: Some(DiagnosticWorkspaceClientCapabilities { refresh_support: Some(true) }),
        inlay_hint: Some(InlayHintWorkspaceClientCapabilities { refresh_support: Some(true) }),
        semantic_tokens: Some(SemanticTokensWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        symbol: Some(WorkspaceSymbolClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        apply_edit: Some(true),
        execute_command: Some(ExecuteCommandClientCapabilities {
            dynamic_registration: Some(false),
        }),
        configuration: Some(true),
        did_change_configuration: Some(DidChangeConfigurationClientCapabilities {
            dynamic_registration: Some(false),
        }),
        did_change_watched_files: Some(DidChangeWatchedFilesClientCapabilities {
            dynamic_registration: Some(true),
            relative_pattern_support: Some(true),
        }),
        workspace_edit: Some(WorkspaceEditClientCapabilities {
            document_changes: Some(true),
            resource_operations: Some(vec![
                ResourceOperationKind::Create,
                ResourceOperationKind::Rename,
                ResourceOperationKind::Delete,
            ]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let diagnostics = DiagnosticsCapabilities {
        tag_support: Some(ClientDiagnosticsTagOptions {
            value_set: vec![DiagnosticTag::Unnecessary, DiagnosticTag::Deprecated],
        }),
        ..Default::default()
    };
    let text_document = TextDocumentClientCapabilities {
        synchronization: Some(TextDocumentSyncClientCapabilities {
            did_save: Some(true),
            ..Default::default()
        }),
        hover: Some(HoverClientCapabilities {
            content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
            ..Default::default()
        }),
        publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
            version_support: Some(true),
            diagnostics_capabilities: diagnostics.clone(),
        }),
        diagnostic: Some(DiagnosticClientCapabilities {
            dynamic_registration: Some(false),
            diagnostics_capabilities: diagnostics,
            ..Default::default()
        }),
        rename: Some(RenameClientCapabilities {
            dynamic_registration: Some(false),
            prepare_support: Some(false),
            ..Default::default()
        }),
        code_action: Some(CodeActionClientCapabilities {
            dynamic_registration: Some(false),
            code_action_literal_support: Some(ClientCodeActionLiteralOptions {
                code_action_kind: ClientCodeActionKindOptions {
                    value_set: vec![
                        CodeActionKind::Empty,
                        CodeActionKind::QuickFix,
                        CodeActionKind::Refactor,
                        CodeActionKind::RefactorExtract,
                        CodeActionKind::RefactorInline,
                        CodeActionKind::RefactorRewrite,
                        CodeActionKind::Source,
                        CodeActionKind::SourceOrganizeImports,
                    ],
                },
            }),
            data_support: Some(true),
            resolve_support: Some(ClientCodeActionResolveOptions {
                properties: vec!["edit".to_string()],
            }),
            ..Default::default()
        }),
        document_symbol: Some(DocumentSymbolClientCapabilities {
            dynamic_registration: Some(false),
            hierarchical_document_symbol_support: Some(true),
            ..Default::default()
        }),
        // Each signature may name its active parameter, as a span rather than text to search for.
        signature_help: Some(SignatureHelpClientCapabilities {
            dynamic_registration: Some(false),
            signature_information: Some(ClientSignatureInformationOptions {
                documentation_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                parameter_information: Some(ClientSignatureParameterInformationOptions {
                    label_offset_support: Some(true),
                }),
                active_parameter_support: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        }),
        // No `resolveSupport`: a round trip per hint costs more than the hint says.
        inlay_hint: Some(InlayHintClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        completion: Some(CompletionClientCapabilities {
            dynamic_registration: Some(false),
            // Fetched for the chosen item: an auto-import's `use` line and the docs beside it.
            completion_item: Some(ClientCompletionItemOptions {
                snippet_support: Some(true),
                documentation_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                label_details_support: Some(true),
                resolve_support: Some(ClientCompletionItemResolveOptions {
                    properties: vec![
                        "additionalTextEdits".to_string(),
                        "documentation".to_string(),
                    ],
                }),
                insert_text_mode_support: Some(ClientCompletionItemInsertTextModeOptions {
                    value_set: vec![InsertTextMode::AsIs, InsertTextMode::AdjustIndentation],
                }),
                ..Default::default()
            }),
            insert_text_mode: Some(InsertTextMode::AdjustIndentation),
            context_support: Some(false),
            ..Default::default()
        }),
        // `augmentsSyntaxTokens`: tree-sitter draws comments, literals and punctuation.
        semantic_tokens: Some(SemanticTokensClientCapabilities {
            dynamic_registration: Some(false),
            requests: ClientSemanticTokensRequestOptions {
                range: Some(ClientSemanticTokensRequestOptionsRange::Bool(true)),
                full: Some(
                    ClientSemanticTokensRequestOptionsFull::ClientSemanticTokensRequestFullDelta(
                        ClientSemanticTokensRequestFullDelta { delta: Some(true) },
                    ),
                ),
            },
            token_types: token_names.types,
            token_modifiers: token_names.modifiers,
            formats: vec![TokenFormat::Relative],
            overlapping_token_support: Some(false),
            multiline_token_support: Some(false),
            server_cancel_support: Some(true),
            augments_syntax_tokens: Some(true),
        }),
        definition: Some(DefinitionClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        declaration: Some(DeclarationClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        type_definition: Some(TypeDefinitionClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        implementation: Some(ImplementationClientCapabilities {
            dynamic_registration: Some(false),
            ..Default::default()
        }),
        references: Some(ReferenceClientCapabilities { dynamic_registration: Some(false) }),
        formatting: Some(DocumentFormattingClientCapabilities {
            dynamic_registration: Some(false),
        }),
        ..Default::default()
    };
    let mut params = InitializeParams {
        process_id: i32::try_from(std::process::id()).ok(),
        capabilities: ClientCapabilities {
            workspace: Some(workspace),
            window: Some(WindowClientCapabilities {
                work_done_progress: Some(true),
                ..Default::default()
            }),
            text_document: Some(text_document),
            // rust-analyzer's experimental "done loading" notification.
            experimental: Some(json!({ "serverStatusNotification": true })),
            ..Default::default()
        },
        client_info: Some(ClientInfo { name: "keydo".to_string(), version: None }),
        initialization_options,
        ..Default::default()
    };
    #[allow(
        deprecated,
        reason = "a client that does not claim `workspaceFolders` names its root in `rootUri`"
    )]
    {
        params.root_uri = Some(Uri(uri::from_path(root)));
    }
    params
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(result: Value) -> Capabilities {
        Capabilities::from_initialize(result)
    }

    /// What a wiring table says about `feature`, or a failure naming the feature it left out.
    fn keyed(wiring: &[(Feature, &'static str)], feature: Feature) -> &'static str {
        wiring
            .iter()
            .find_map(|(listed, key)| (*listed == feature).then_some(*key))
            .unwrap_or_else(|| panic!("{} is missing from this table", feature.label()))
    }

    /// The capabilities a server sent under `textDocumentSync`.
    fn sync(value: Value) -> Capabilities {
        read(json!({ "capabilities": { "textDocumentSync": value } }))
    }

    #[test]
    fn servers_are_told_that_tags_are_drawn_however_diagnostics_arrive() {
        let params = client(Path::new("/w"), None, TokenNames::default());
        let sent = serde_json::to_value(&params.capabilities).expect("capabilities");

        for channel in ["publishDiagnostics", "diagnostic"] {
            let tags = &sent["textDocument"][channel]["tagSupport"];
            assert_eq!(tags, &json!({ "valueSet": [1, 2] }), "{channel}");
        }
    }

    #[test]
    fn a_server_that_says_nothing_offers_nothing_but_still_takes_documents() {
        let capabilities = read(json!({}));

        assert_eq!(capabilities, Capabilities::default());
        assert_eq!(capabilities.sync, Sync::Full, "a silent server is still sent its documents");
        assert!(!capabilities.hover);
    }

    #[test]
    fn the_namespace_a_server_files_pulled_diagnostics_under_is_read() {
        let capabilities = read(json!({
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
        let capabilities = read(json!({
            "capabilities": {
                "diagnosticProvider": { "interFileDependencies": false, "workspaceDiagnostics": false }
            }
        }));

        assert!(capabilities.pull_diagnostics);
        assert_eq!(capabilities.diagnostic_identifier, None);
    }

    #[test]
    fn a_capability_counts_as_offered_whether_it_is_true_or_an_options_object() {
        let capabilities = read(json!({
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
        let resolves = read(json!({
            "capabilities": { "codeActionProvider": { "resolveProvider": true } }
        }));
        assert!(resolves.code_action && resolves.code_action_resolve);

        for bare in [json!(true), json!({ "codeActionKinds": ["quickfix"] })] {
            let read = read(json!({
                "capabilities": { "codeActionProvider": bare }
            }));
            assert!(read.code_action, "{bare} still offers code actions");
            assert!(!read.code_action_resolve, "{bare} says nothing about resolving");
        }
    }

    #[test]
    fn whether_a_server_resolves_completion_items_is_read_from_the_options_object() {
        let resolves = read(json!({
            "capabilities": { "completionProvider": { "resolveProvider": true } }
        }));
        assert!(resolves.completion && resolves.completion_resolve);

        let bare = read(json!({
            "capabilities": { "completionProvider": { "triggerCharacters": ["."] } }
        }));
        assert!(bare.completion && !bare.completion_resolve);
    }

    #[test]
    fn the_client_says_it_fetches_an_items_extra_edits_on_accept() {
        let sent = serde_json::to_value(client(Path::new("/work"), None, TokenNames::default()))
            .expect("serializes");
        let resolvable = &sent["capabilities"]["textDocument"]["completion"]["completionItem"]["resolveSupport"]
            ["properties"];

        assert_eq!(resolvable, &json!(["additionalTextEdits", "documentation"]));
    }

    #[test]
    fn the_client_says_it_adjusts_an_items_indentation() {
        let sent = serde_json::to_value(client(Path::new("/work"), None, TokenNames::default()))
            .expect("serializes");
        let text_document = &sent["capabilities"]["textDocument"];

        assert_eq!(
            text_document["completion"]["completionItem"]["insertTextModeSupport"],
            json!({ "valueSet": [1, 2] })
        );
        assert_eq!(text_document["completion"]["insertTextMode"], json!(2), "adjusting by default");
    }

    #[test]
    fn a_capability_that_does_not_read_costs_only_itself() {
        let capabilities = read(json!({
            "capabilities": {
                "hoverProvider": true,
                "completionProvider": { "triggerCharacters": "." },
                "diagnosticProvider": { "identifier": "rust-analyzer" },
            }
        }));

        assert!(capabilities.hover);
        assert!(capabilities.completion, "offered still");
        assert!(capabilities.completion_triggers.is_empty(), "trigger characters are a list");
        assert!(!capabilities.pull_diagnostics, "the spec requires both dependency flags");
    }

    #[test]
    fn a_capability_explicitly_refused_is_not_offered() {
        let capabilities = read(json!({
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
            read(json!({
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
            (Feature::Declaration, "declarationProvider"),
            (Feature::TypeDefinition, "typeDefinitionProvider"),
            (Feature::Implementation, "implementationProvider"),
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
            (Feature::SemanticTokens, "semanticTokensProvider"),
        ];
        // The least each capability can be and still offer its feature.
        let offering = |key: &str| match key {
            "signatureHelpProvider" | "completionProvider" => json!({}),
            "executeCommandProvider" => json!({ "commands": [] }),
            "semanticTokensProvider" => {
                json!({ "legend": { "tokenTypes": [], "tokenModifiers": [] }, "full": true })
            }
            _ => json!(true),
        };

        assert_eq!(wiring.len(), Feature::ALL.len(), "every feature belongs in this table");

        for &feature in Feature::ALL {
            let key = keyed(&wiring, feature);
            let only = read(json!({
                "capabilities": { key: offering(key) }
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
    fn every_feature_is_asked_by_its_own_request() {
        let wiring = [
            (HoverRequest::FEATURE, Feature::Hover),
            (DefinitionRequest::FEATURE, Feature::Definition),
            (DeclarationRequest::FEATURE, Feature::Declaration),
            (TypeDefinitionRequest::FEATURE, Feature::TypeDefinition),
            (ImplementationRequest::FEATURE, Feature::Implementation),
            (ReferencesRequest::FEATURE, Feature::References),
            (DocumentFormattingRequest::FEATURE, Feature::Formatting),
            (RenameRequest::FEATURE, Feature::Rename),
            (CodeActionRequest::FEATURE, Feature::CodeAction),
            (DocumentSymbolRequest::FEATURE, Feature::DocumentSymbol),
            (WorkspaceSymbolRequest::FEATURE, Feature::WorkspaceSymbol),
            (SignatureHelpRequest::FEATURE, Feature::SignatureHelp),
            (CompletionRequest::FEATURE, Feature::Completion),
            (InlayHintRequest::FEATURE, Feature::InlayHint),
            (ExecuteCommandRequest::FEATURE, Feature::ExecuteCommand),
            (SemanticTokensRequest::FEATURE, Feature::SemanticTokens),
        ];

        assert_eq!(wiring.len(), Feature::ALL.len(), "every feature belongs in this table");
        for (asked, feature) in wiring {
            assert_eq!(asked, feature, "{} is asked by another feature's request", feature.label());
        }
    }

    fn tokens_offered(provider: Value) -> Option<TokensRequest> {
        let legend = json!({ "tokenTypes": [], "tokenModifiers": [] });
        let mut provider = provider;
        provider["legend"] = legend;
        read(json!({ "capabilities": { "semanticTokensProvider": provider } }))
            .semantic_tokens
            .map(|offer| offer.request)
    }

    #[test]
    fn a_server_answering_only_ranges_is_asked_for_the_whole_document_as_one() {
        assert_eq!(
            tokens_offered(json!({ "full": { "delta": true }, "range": true })),
            Some(TokensRequest::Full { delta: true })
        );
        assert_eq!(
            tokens_offered(json!({ "full": true })),
            Some(TokensRequest::Full { delta: false })
        );
        assert_eq!(tokens_offered(json!({ "range": true })), Some(TokensRequest::Range));
        assert_eq!(
            tokens_offered(json!({ "full": false, "range": {} })),
            Some(TokensRequest::Range)
        );
        assert_eq!(tokens_offered(json!({ "full": false, "range": false })), None);
        assert_eq!(tokens_offered(json!({})), None);
    }
}
