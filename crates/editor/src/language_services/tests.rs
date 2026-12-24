// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;
use crate::EditorBuffer;

fn service(language: Language) -> SyntaxLanguageService {
    SyntaxLanguageService::for_language(language)
}
fn snapshot(text: &str) -> BufferSnapshot {
    EditorBuffer::from_text(text).snapshot()
}

#[test]
fn utf16_positions_round_trip_unicode() {
    let snap = snapshot("😀 café\nnext");
    let p = LspPosition::from_position(&snap, Position::new(0, 3));
    assert_eq!(p.character, 4);
    assert_eq!(p.to_position(&snap), Position::new(0, 3));
}

#[test]
fn diagnostics_have_typed_ranges() {
    let snap = snapshot("fn main( {\n");
    let result = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Diagnostics,
            &CancellationToken::default(),
        )
        .unwrap();
    let LanguageServiceResponse::Diagnostics(items) = result else {
        panic!("wrong response")
    };
    assert!(!items.is_empty());
    assert!(items
        .iter()
        .all(|item| item.range.to_text_range(&snap).start <= snap.byte_len()));
}

#[test]
fn semantic_tokens_map_to_source_ranges() {
    let snap = snapshot("fn main() { let answer = 1; }");
    let result = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::SemanticTokens,
            &CancellationToken::default(),
        )
        .unwrap();
    let LanguageServiceResponse::SemanticTokens(items) = result else {
        panic!("wrong response")
    };
    assert!(items.iter().any(|item| item.token_type == "keyword"));
    assert!(items
        .iter()
        .all(|item| item.range.to_text_range(&snap).start < snap.byte_len()));
}

#[test]
fn inlay_hints_are_capability_gated_and_revision_bound() {
    assert!(!service(Language::Rust)
        .capabilities()
        .supports(LanguageServiceCapability::InlayHints));

    let mut state = LanguageServiceState::new(DocumentVersion::new(1));
    let hint = InlayHint {
        position: LspPosition {
            line: 0,
            character: 2,
        },
        label: ": i32".into(),
        kind: InlayHintKind::Type,
        tooltip: None,
        padding_left: true,
        padding_right: false,
    };
    assert!(state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::InlayHints(vec![hint.clone()])),
    }));
    assert_eq!(state.snapshot().inlay_hints, vec![hint]);

    state.set_document_generation(DocumentVersion::new(2), 1);
    assert!(state.snapshot().inlay_hints.is_empty());
}

#[test]
fn document_colors_are_revision_bound_and_cleared_on_document_sync() {
    let color = DocumentColor {
        range: LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 0,
                character: 4,
            },
        },
        color: DocumentColorValue {
            red: 255,
            green: 0,
            blue: 128,
            alpha: 255,
        },
    };
    let mut state = LanguageServiceState::new(DocumentVersion::new(1));
    assert!(state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::DocumentColors(vec![color])),
    }));
    assert_eq!(state.snapshot().document_colors, vec![color]);

    state.set_document_generation(DocumentVersion::new(2), 1);
    assert!(state.snapshot().document_colors.is_empty());
    assert!(!state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::DocumentColors(vec![color])),
    }));
}

#[test]
fn document_symbols_are_revision_bound_and_distinguish_empty_from_unrequested() {
    let symbol = DocumentSymbol {
        name: "main".into(),
        kind: crate::SymbolKind::Function,
        line: 2,
        range: TextRange::new(12, 42),
        name_range: TextRange::new(15, 19),
    };
    let mut state = LanguageServiceState::new(DocumentVersion::new(1));
    assert_eq!(state.snapshot().document_symbols, None);
    assert!(state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::DocumentSymbols(vec![
            symbol.clone()
        ])),
    }));
    assert_eq!(state.snapshot().document_symbols, Some(vec![symbol]));

    state.set_document_generation(DocumentVersion::new(2), 1);
    assert_eq!(state.snapshot().document_symbols, None);
    assert!(!state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::DocumentSymbols(Vec::new())),
    }));
}

#[test]
fn completion_is_filtered_and_sorted() {
    let snap = snapshot("fn main() { ma }");
    let result = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Completion {
                position: LspPosition {
                    line: 0,
                    character: 16,
                },
                trigger: None,
            },
            &CancellationToken::default(),
        )
        .unwrap();
    let LanguageServiceResponse::Completion(items) = result else {
        panic!("wrong response")
    };
    assert!(items.items.iter().any(|item| item.label == "main"));
    assert!(items
        .items
        .windows(2)
        .all(|pair| pair[0].label <= pair[1].label || pair[0].sort_text <= pair[1].sort_text));
}

#[test]
fn navigation_hover_and_rename_are_real_contracts() {
    let snap = snapshot("fn greet() {}\nfn main() { greet(); }");
    let pos = LspPosition {
        line: 1,
        character: 16,
    };
    let hover = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Hover { position: pos },
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(matches!(hover, LanguageServiceResponse::Hover(Some(_))));
    assert_eq!(
        LanguageServiceRequest::TypeDefinition { position: pos }.capability(),
        LanguageServiceCapability::TypeDefinition
    );
    assert_eq!(
        LanguageServiceRequest::Declaration { position: pos }.capability(),
        LanguageServiceCapability::Declaration
    );
    assert_eq!(
        LanguageServiceRequest::Implementation { position: pos }.capability(),
        LanguageServiceCapability::Implementation
    );
    assert!(!LanguageServiceCapabilities::SYNTAX_DERIVED
        .supports(LanguageServiceCapability::Declaration));
    assert!(!LanguageServiceCapabilities::SYNTAX_DERIVED
        .supports(LanguageServiceCapability::Implementation));
    assert!(!LanguageServiceCapabilities::SYNTAX_DERIVED
        .supports(LanguageServiceCapability::TypeDefinition));
    let definition = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Definition { position: pos },
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(
        matches!(definition, LanguageServiceResponse::Definition(ref items) if !items.is_empty())
    );
    let rename = service(Language::Rust)
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Rename {
                position: pos,
                new_name: "welcome".into(),
            },
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(matches!(rename, LanguageServiceResponse::Rename(ref edits) if edits.len() == 2));
}

#[test]
fn call_hierarchy_is_a_separate_lsp_capability() {
    let snapshot = snapshot("fn caller() { callee(); }\nfn callee() {}\n");
    let position = LspPosition {
        line: 0,
        character: 5,
    };
    let request = LanguageServiceRequest::PrepareCallHierarchy { position };
    assert_eq!(
        request.capability(),
        LanguageServiceCapability::CallHierarchy
    );
    assert!(!service(Language::Rust)
        .capabilities()
        .supports(LanguageServiceCapability::CallHierarchy));
    assert!(matches!(
        service(Language::Rust).request(
            &snapshot,
            DocumentVersion::new(1),
            request,
            &CancellationToken::default(),
        ),
        Err(LanguageServiceError::UnsupportedCapability(
            LanguageServiceCapability::CallHierarchy
        ))
    ));
}

#[test]
fn code_lens_and_execute_command_are_explicit_lsp_capabilities() {
    let snapshot = snapshot("fn main() {}\n");
    for (request, capability) in [
        (
            LanguageServiceRequest::CodeLenses,
            LanguageServiceCapability::CodeLens,
        ),
        (
            LanguageServiceRequest::ExecuteCommand {
                command: "fixture.run".to_string(),
                arguments: Vec::new(),
            },
            LanguageServiceCapability::ExecuteCommand,
        ),
    ] {
        assert_eq!(request.capability(), capability);
        assert!(!service(Language::Rust).capabilities().supports(capability));
        assert!(matches!(
            service(Language::Rust).request(
                &snapshot,
                DocumentVersion::new(1),
                request,
                &CancellationToken::default(),
            ),
            Err(LanguageServiceError::UnsupportedCapability(actual)) if actual == capability
        ));
    }
}

#[test]
fn document_links_and_resolution_are_explicit_lsp_capabilities() {
    let snapshot = snapshot("https://example.com\n");
    let range = LspRange {
        start: LspPosition {
            line: 0,
            character: 0,
        },
        end: LspPosition {
            line: 0,
            character: 19,
        },
    };
    for (request, capability) in [
        (
            LanguageServiceRequest::DocumentLinks,
            LanguageServiceCapability::DocumentLinks,
        ),
        (
            LanguageServiceRequest::ResolveDocumentLink {
                link: DocumentLink {
                    range,
                    target: None,
                    tooltip: None,
                    data: Some(serde_json::json!({ "resolve": true })),
                },
            },
            LanguageServiceCapability::DocumentLinkResolve,
        ),
    ] {
        assert_eq!(request.capability(), capability);
        assert!(!service(Language::Rust).capabilities().supports(capability));
        assert!(matches!(
            service(Language::Rust).request(
                &snapshot,
                DocumentVersion::new(1),
                request,
                &CancellationToken::default(),
            ),
            Err(LanguageServiceError::UnsupportedCapability(actual)) if actual == capability
        ));
    }
}

#[test]
fn unsupported_languages_are_explicit() {
    let registry = default_registry();
    let snap = snapshot("[x]");
    let result = registry.request(
        LanguageId::new(Language::Toml),
        &snap,
        DocumentVersion::new(1),
        LanguageServiceRequest::Diagnostics,
        &CancellationToken::default(),
    );
    assert!(matches!(
        result,
        Err(LanguageServiceError::UnsupportedLanguage(_))
    ));
}

#[test]
fn stale_results_are_rejected_by_version_and_generation() {
    let mut state = LanguageServiceState::new(DocumentVersion::new(1));
    let (_, generation) = state.begin_request(DocumentVersion::new(1));
    state.update_version(DocumentVersion::new(2));
    let result = LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation,
        response: Ok(LanguageServiceResponse::Diagnostics(Vec::new())),
    };
    assert!(!state.apply(result));
}

#[test]
fn signature_help_state_is_versioned_and_cleared_for_empty_results() {
    let mut state = LanguageServiceState::new(DocumentVersion::new(1));
    let signature = SignatureHelp {
        label: "call(value: i32)".into(),
        documentation: Some("Calls the function.".into()),
    };
    assert!(state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::SignatureHelp(Some(
            signature.clone(),
        ))),
    }));
    assert_eq!(state.snapshot().signature_help, Some(signature));

    assert!(state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(1),
        generation: 0,
        response: Ok(LanguageServiceResponse::SignatureHelp(None)),
    }));
    assert!(state.snapshot().signature_help.is_none());

    assert!(!state.apply(LanguageServiceResult {
        server: LanguageServerId::new("test"),
        version: DocumentVersion::new(0),
        generation: 0,
        response: Ok(LanguageServiceResponse::SignatureHelp(Some(
            SignatureHelp {
                label: "stale()".into(),
                documentation: None,
            },
        ))),
    }));
    assert!(state.snapshot().signature_help.is_none());
}

#[test]
fn cancellation_is_mapped_to_typed_error() {
    let token = CancellationToken::default();
    token.cancel();
    let result = service(Language::Python).request(
        &snapshot("def x():"),
        DocumentVersion::new(1),
        LanguageServiceRequest::Diagnostics,
        &token,
    );
    assert_eq!(result, Err(LanguageServiceError::Cancelled));
}

#[test]
fn local_provider_has_folding_and_formatting() {
    let snap = snapshot("fn main() {  \n}\n");
    let provider = service(Language::Rust);
    let folds = provider
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::FoldingRanges,
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(
        matches!(folds, LanguageServiceResponse::FoldingRanges(ref items) if !items.is_empty())
    );
    let formatting = provider
        .request(
            &snap,
            DocumentVersion::new(1),
            LanguageServiceRequest::Formatting,
            &CancellationToken::default(),
        )
        .unwrap();
    assert!(
        matches!(formatting, LanguageServiceResponse::Formatting(ref edits) if !edits.is_empty())
    );
}

#[test]
fn local_edit_capabilities_are_reported_and_routed() {
    let registry = default_registry();
    let rust = LanguageId::new(Language::Rust);
    let python = LanguageId::new(Language::Python);
    assert_eq!(
        registry.edit_capabilities(rust),
        Some(LanguageServiceEditCapabilities {
            format_selection: true,
            organize_imports: true,
        })
    );
    assert_eq!(
        registry.edit_capabilities(python),
        Some(LanguageServiceEditCapabilities {
            format_selection: true,
            organize_imports: false,
        })
    );

    let result = registry
        .request_edit(
            rust,
            &snapshot("a  \nb  \n"),
            DocumentVersion::new(4),
            LanguageServiceEditRequest::FormatSelection {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 3,
                    },
                },
            },
            &CancellationToken::default(),
        )
        .unwrap();
    assert_eq!(
        result,
        LanguageServiceEditResponse::Formatting(vec![Edit::new(TextRange::new(1, 3), "",)])
    );
}

#[test]
fn rust_organize_imports_is_deterministic_and_safe() {
    let registry = default_registry();
    let result = registry
        .request_edit(
            LanguageId::new(Language::Rust),
            &snapshot("use z::Thing;\nuse a::Thing;\nfn main() {}\n"),
            DocumentVersion::new(1),
            LanguageServiceEditRequest::OrganizeImports,
            &CancellationToken::default(),
        )
        .unwrap();
    let LanguageServiceEditResponse::OrganizeImports(edits) = result else {
        panic!("wrong response")
    };
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].range, TextRange::new(0, 13));
    assert_eq!(edits[0].replacement, "use a::Thing;");
    assert_eq!(edits[1].range, TextRange::new(14, 27));
    assert_eq!(edits[1].replacement, "use z::Thing;");
}

#[test]
fn unsupported_edit_capability_is_typed_and_cancellation_is_honest() {
    let registry = default_registry();
    let unsupported = registry.request_edit(
        LanguageId::new(Language::Python),
        &snapshot("import z\nimport a\n"),
        DocumentVersion::new(1),
        LanguageServiceEditRequest::OrganizeImports,
        &CancellationToken::default(),
    );
    assert_eq!(
        unsupported,
        Err(LanguageServiceError::UnsupportedEditCapability(
            LanguageServiceEditCapability::OrganizeImports,
        ))
    );

    let cancellation = CancellationToken::default();
    cancellation.cancel();
    let cancelled = registry.request_edit(
        LanguageId::new(Language::Rust),
        &snapshot("use z::Thing;\n"),
        DocumentVersion::new(1),
        LanguageServiceEditRequest::FormatSelection {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 0,
                },
                end: LspPosition {
                    line: 0,
                    character: 1,
                },
            },
        },
        &cancellation,
    );
    assert_eq!(cancelled, Err(LanguageServiceError::Cancelled));
}

#[test]
fn background_request_returns_generation_metadata() {
    let registry = default_registry();
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = registry
        .request_in_background(
            BackgroundRequest {
                language: LanguageId::new(Language::Json),
                snapshot: snapshot("{\"x\": 1}"),
                version: DocumentVersion::new(7),
                generation: 3,
                request: LanguageServiceRequest::Diagnostics,
                cancellation: CancellationToken::default(),
            },
            move |result| {
                tx.send(result).expect("test receiver remains alive");
            },
        )
        .expect("provider exists");
    handle.join().expect("provider thread exits");
    let result = rx.recv().expect("background result");
    assert_eq!(result.version, DocumentVersion::new(7));
    assert_eq!(result.generation, 3);
}
