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
    assert_eq!(tokens_offered(json!({ "full": true })), Some(TokensRequest::Full { delta: false }));
    assert_eq!(tokens_offered(json!({ "range": true })), Some(TokensRequest::Range));
    assert_eq!(tokens_offered(json!({ "full": false, "range": {} })), Some(TokensRequest::Range));
    assert_eq!(tokens_offered(json!({ "full": false, "range": false })), None);
    assert_eq!(tokens_offered(json!({})), None);
}
