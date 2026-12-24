use super::*;
use crate::{EditorBuffer, Language};

fn snapshot(text: &str) -> BufferSnapshot {
    EditorBuffer::from_text(text).snapshot()
}

#[test]
fn framing_handles_split_headers_and_bodies() {
    let mut framer = ContentLengthFramer::default();
    assert!(framer.push(b"Content-Length: 7\r\n\r").is_empty());
    assert_eq!(framer.push(b"\n{\"x\":1}").len(), 1);
}

#[test]
fn oversized_body_is_skipped_across_pushes_and_next_frame_parses() {
    let mut framer = ContentLengthFramer::new(8);
    let mut frames = framer.push(b"Content-Length: 23\r\n\r\nContent-Length: 2\r");
    frames.extend(framer.push(b"\n\r\n{}Content-Length: 2\r\n\r\n{}"));
    assert_eq!(
        frames,
        vec![Err(FrameError::BodyTooLarge(23)), Ok(b"{}".to_vec()),]
    );
}

#[test]
fn malformed_header_recovers_for_next_frame() {
    let mut framer = ContentLengthFramer::default();
    let frames = framer.push(b"Nope: x\r\n\r\nContent-Length: 2\r\n\r\n{} ");
    assert!(matches!(
        frames.first(),
        Some(Err(FrameError::MissingContentLength))
    ));
    assert_eq!(frames.iter().filter(|frame| frame.is_ok()).count(), 1);
}

#[test]
fn lsp_mapping_covers_common_values() {
    let snap = snapshot("fn main() {}\n");
    let completion = parse_completion(&json!([
        { "label": "main", "kind": 3 },
        {
            "label": "function snippet",
            "kind": 15,
            "insertTextFormat": 2,
            "textEdit": {
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 2 }
                },
                "newText": "fn ${1:name}"
            }
        }
    ]));
    assert_eq!(completion.items[0].kind, CompletionKind::Function);
    assert_eq!(
        completion.items[1].text_format,
        CompletionTextFormat::Snippet
    );
    assert_eq!(
        completion.items[1].text_edit_range,
        Some(LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 0,
                character: 2,
            },
        })
    );
    assert_eq!(completion.items[1].insert_text, "fn ${1:name}");
    let edits = parse_text_edits(
        "file:///x",
        &snap,
        &json!([{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 2 } }, "newText": "pub" }]),
    );
    assert_eq!(edits[0].replacement, "pub");
    let locations = parse_locations(&json!([
        { "uri": "file:///x", "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 2 } } },
        { "targetUri": "file:///y", "targetRange": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 5 } }, "targetSelectionRange": { "start": { "line": 3, "character": 1 }, "end": { "line": 3, "character": 4 } } }
    ]));
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].uri.as_deref(), Some("file:///x"));
    assert_eq!(locations[0].range.start.line, 0);
    assert_eq!(locations[1].uri.as_deref(), Some("file:///y"));
    assert_eq!(locations[1].range.start.line, 3);
    assert_eq!(locations[1].selection_range.start.character, 1);
}

#[test]
fn type_definition_uses_its_lsp_method_and_position() {
    let position = LspPosition {
        line: 2,
        character: 4,
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::TypeDefinition { position },
    );
    assert_eq!(method, "textDocument/typeDefinition");
    assert_eq!(params["textDocument"]["uri"], "file:///fixture.rs");
    assert_eq!(params["position"], json!({ "line": 2, "character": 4 }));
}

#[test]
fn workspace_symbol_request_uses_query_without_document_params() {
    let request = LanguageServiceRequest::WorkspaceSymbols {
        query: "Widget".into(),
    };
    let (method, params) = request_parts("file:///ignored.rs", &request);
    assert_eq!(method, "workspace/symbol");
    assert_eq!(params, json!({ "query": "Widget" }));
    assert_eq!(
        request.capability(),
        crate::LanguageServiceCapability::WorkspaceSymbols
    );
}

#[test]
fn workspace_symbol_responses_keep_file_and_selection_ranges() {
    let symbols = parse_workspace_symbols(&json!([
        {
            "name": "render",
            "containerName": "Widget",
            "kind": 12,
            "location": {
                "uri": "file:///src/widget.rs",
                "range": {
                    "start": { "line": 8, "character": 4 },
                    "end": { "line": 8, "character": 10 }
                }
            }
        },
        { "name": "Widget", "location": "file:///src/lib.rs" },
        { "name": "invalid", "location": { "range": {} } }
    ]));
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[0].name, "Widget::render");
    assert_eq!(symbols[0].uri.as_deref(), Some("file:///src/widget.rs"));
    assert_eq!(symbols[0].selection_range.start.line, 8);
    assert_eq!(symbols[0].selection_range.start.character, 4);
    assert_eq!(symbols[1].uri.as_deref(), Some("file:///src/lib.rs"));
    assert_eq!(symbols[1].selection_range.start.line, 0);
}

#[test]
fn declaration_and_implementation_use_distinct_lsp_methods() {
    let position = LspPosition {
        line: 4,
        character: 2,
    };
    for (request, expected_method) in [
        (
            LanguageServiceRequest::Declaration { position },
            "textDocument/declaration",
        ),
        (
            LanguageServiceRequest::Implementation { position },
            "textDocument/implementation",
        ),
    ] {
        let (method, params) = request_parts("file:///fixture.rs", &request);
        assert_eq!(method, expected_method);
        assert_eq!(params["textDocument"]["uri"], "file:///fixture.rs");
        assert_eq!(params["position"], json!({ "line": 4, "character": 2 }));
    }
}

#[test]
fn call_hierarchy_requests_keep_the_typed_item_payload() {
    let position = LspPosition {
        line: 3,
        character: 8,
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::PrepareCallHierarchy { position },
    );
    assert_eq!(method, "textDocument/prepareCallHierarchy");
    assert_eq!(params["textDocument"]["uri"], "file:///fixture.rs");
    assert_eq!(params["position"], json!({ "line": 3, "character": 8 }));

    let item = CallHierarchyItem {
        name: "caller".into(),
        kind: 12,
        uri: "file:///fixture.rs".into(),
        range: LspRange {
            start: position,
            end: position,
        },
        selection_range: LspRange {
            start: position,
            end: position,
        },
        detail: Some("module::caller".into()),
        tags: vec![1],
        data: Some(json!({ "serverToken": "keep-me" })),
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::IncomingCalls { item: item.clone() },
    );
    assert_eq!(method, "callHierarchy/incomingCalls");
    assert_eq!(params["item"]["data"]["serverToken"], "keep-me");
    assert_eq!(params["item"]["detail"], "module::caller");

    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::OutgoingCalls { item },
    );
    assert_eq!(method, "callHierarchy/outgoingCalls");
    assert_eq!(params["item"]["kind"], 12);
}

#[test]
fn call_hierarchy_results_parse_items_and_call_ranges() {
    let item = json!({
        "name": "caller",
        "kind": 12,
        "uri": "file:///repo/src/lib.rs",
        "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 4, "character": 1 } },
        "selectionRange": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 10 } },
        "detail": "module::caller",
        "tags": [1],
        "data": { "id": 7 }
    });
    let prepared = parse_call_hierarchy_items(&json!([item.clone()]));
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].name, "caller");
    assert_eq!(prepared[0].detail.as_deref(), Some("module::caller"));
    assert_eq!(prepared[0].tags, vec![1]);
    assert_eq!(prepared[0].data, Some(json!({ "id": 7 })));

    let calls = parse_call_hierarchy_calls(
        &json!([{
            "from": item,
            "fromRanges": [{
                "start": { "line": 3, "character": 6 },
                "end": { "line": 3, "character": 12 }
            }]
        }]),
        "from",
    );
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].item.uri, "file:///repo/src/lib.rs");
    assert_eq!(
        calls[0].ranges[0].start,
        LspPosition {
            line: 3,
            character: 6
        }
    );
    assert!(parse_call_hierarchy_calls(&json!([{}]), "to").is_empty());
}

#[test]
fn code_lens_requests_preserve_server_data_and_commands() {
    let range = LspRange {
        start: LspPosition {
            line: 1,
            character: 0,
        },
        end: LspPosition {
            line: 1,
            character: 10,
        },
    };
    let (method, params) = request_parts("file:///fixture.rs", &LanguageServiceRequest::CodeLenses);
    assert_eq!(method, "textDocument/codeLens");
    assert_eq!(params["textDocument"]["uri"], "file:///fixture.rs");
    assert!(params.get("range").is_none());

    let lenses = parse_code_lenses(&json!([{
        "range": range_value(range),
        "data": { "resolve": 7 }
    }]));
    assert_eq!(lenses.len(), 1);
    assert!(lenses[0].command.is_none());
    assert_eq!(lenses[0].data, Some(json!({ "resolve": 7 })));
    let resolved = CodeLens {
        range,
        command: Some(LanguageServiceCommand {
            title: "Run tests".into(),
            command: "fixture.run".into(),
            arguments: vec![json!({ "target": "main" })],
        }),
        data: Some(json!({ "resolve": 7 })),
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::ResolveCodeLens {
            lens: resolved.clone(),
        },
    );
    assert_eq!(method, "codeLens/resolve");
    assert_eq!(params, code_lens_value(&resolved));

    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::ExecuteCommand {
            command: "fixture.run".into(),
            arguments: vec![json!({ "target": "main" })],
        },
    );
    assert_eq!(method, "workspace/executeCommand");
    assert_eq!(params["command"], "fixture.run");
    assert_eq!(params["arguments"][0]["target"], "main");
}

#[test]
fn document_link_requests_resolve_targets_and_preserve_data() {
    let range = LspRange {
        start: LspPosition {
            line: 2,
            character: 4,
        },
        end: LspPosition {
            line: 2,
            character: 8,
        },
    };
    let (method, params) =
        request_parts("file:///fixture.rs", &LanguageServiceRequest::DocumentLinks);
    assert_eq!(method, "textDocument/documentLink");
    assert_eq!(params["textDocument"]["uri"], "file:///fixture.rs");
    assert!(params.get("range").is_none());

    let links = parse_document_links(&json!([{
        "range": range_value(range),
        "data": { "resolve": 7 }
    }]));
    assert_eq!(links.len(), 1);
    assert!(links[0].target.is_none());
    assert_eq!(links[0].data, Some(json!({ "resolve": 7 })));

    let resolved = DocumentLink {
        range,
        target: Some("https://example.com/docs".into()),
        tooltip: Some("Open documentation".into()),
        data: Some(json!({ "resolve": 7 })),
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::ResolveDocumentLink {
            link: resolved.clone(),
        },
    );
    assert_eq!(method, "documentLink/resolve");
    assert_eq!(params, document_link_value(&resolved));
    assert_eq!(parse_document_link(&params), Some(resolved));
}

#[test]
fn inlay_hints_use_the_lsp_range_and_parse_labels_without_editing_text() {
    let range = LspRange {
        start: LspPosition {
            line: 0,
            character: 0,
        },
        end: LspPosition {
            line: 0,
            character: 10,
        },
    };
    let (method, params) = request_parts(
        "file:///fixture.rs",
        &LanguageServiceRequest::InlayHints { range },
    );
    assert_eq!(method, "textDocument/inlayHint");
    assert_eq!(params["range"], range_value(range));

    let snap = snapshot("let value = 1;");
    let hints = parse_inlay_hints(
        &snap,
        &json!([
            { "position": { "line": 0, "character": 9 }, "label": [{ "value": "value" }, { "value": ": i32" }], "kind": 1, "paddingLeft": true },
            { "position": { "line": 2, "character": 0 }, "label": "stale" }
        ]),
    );
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].label, "value: i32");
    assert_eq!(hints[0].kind, InlayHintKind::Type);
    assert!(hints[0].padding_left);
    assert_eq!(snap.text(), "let value = 1;");
}

#[test]
fn document_colors_use_lsp_method_and_ignore_invalid_values() {
    let (method, params) = request_parts(
        "file:///colors.css",
        &LanguageServiceRequest::DocumentColors,
    );
    assert_eq!(method, "textDocument/documentColor");
    assert_eq!(params["textDocument"]["uri"], "file:///colors.css");

    let snap = snapshot("color: #ff00aa;");
    let colors = parse_document_colors(
        &snap,
        &json!([
            { "range": { "start": { "line": 0, "character": 7 }, "end": { "line": 0, "character": 14 } }, "color": { "red": 1.0, "green": 0.0, "blue": 170.0 / 255.0, "alpha": 0.5 } },
            { "range": { "start": { "line": 4, "character": 0 }, "end": { "line": 4, "character": 1 } }, "color": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 } },
            { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 2 } }, "color": { "red": 1.5, "green": 0.0, "blue": 0.0, "alpha": 1.0 } }
        ]),
    );
    assert_eq!(colors.len(), 1);
    assert_eq!(colors[0].color.red, 255);
    assert_eq!(colors[0].color.green, 0);
    assert_eq!(colors[0].color.blue, 170);
    assert_eq!(colors[0].color.alpha, 128);
    assert_eq!(colors[0].range.start.character, 7);
}

#[test]
fn advertised_capabilities_are_explicit() {
    let (capabilities, types) = parse_server_capabilities(
        &json!({ "capabilities": { "hoverProvider": true, "declarationProvider": true, "implementationProvider": true, "typeDefinitionProvider": true, "workspaceSymbolProvider": true, "callHierarchyProvider": true, "codeLensProvider": { "resolveProvider": true }, "executeCommandProvider": { "commands": ["fixture.run"] }, "documentLinkProvider": { "resolveProvider": true }, "inlayHintProvider": { "resolveProvider": true }, "colorProvider": true, "semanticTokensProvider": { "legend": { "tokenTypes": ["type"] } } } }),
    );
    assert!(capabilities.hover);
    assert!(capabilities.document_colors);
    assert!(capabilities.declaration);
    assert!(capabilities.implementation);
    assert!(capabilities.type_definition);
    assert!(capabilities.workspace_symbols);
    assert!(capabilities.call_hierarchy);
    assert!(capabilities.code_lens);
    assert!(capabilities.code_lens_resolve);
    assert!(capabilities.execute_command);
    assert!(capabilities.document_links);
    assert!(capabilities.document_link_resolve);
    assert!(capabilities.inlay_hints);
    assert!(!capabilities.completion);
    assert_eq!(types, vec!["type"]);
}

#[test]
fn edit_request_mapping_uses_typed_ranges_and_protocol_options() {
    let snap = snapshot("use z::Z;\nuse a::A;\n");
    let range = LspRange {
        start: LspPosition {
            line: 0,
            character: 2,
        },
        end: LspPosition {
            line: 1,
            character: 8,
        },
    };
    let (method, params) = edit_request_parts(
        "file:///fixture",
        &snap,
        &LanguageServiceEditRequest::FormatSelection { range },
    );
    assert_eq!(method, "textDocument/rangeFormatting");
    assert_eq!(params["textDocument"]["uri"], "file:///fixture");
    assert_eq!(params["range"], range_value(range));
    assert_eq!(
        params["options"],
        json!({ "tabSize": 4, "insertSpaces": true })
    );

    let (method, params) = edit_request_parts(
        "file:///fixture",
        &snap,
        &LanguageServiceEditRequest::OrganizeImports,
    );
    assert_eq!(method, "textDocument/codeAction");
    assert_eq!(
        params["range"]["start"],
        json!({ "line": 0, "character": 0 })
    );
    assert_eq!(params["range"]["end"], json!({ "line": 2, "character": 0 }));
    assert_eq!(params["context"]["only"], json!(["source.organizeImports"]));
}

#[test]
fn edit_capability_parsing_requires_the_advertised_operation() {
    let capabilities = parse_server_edit_capabilities(&json!({
        "capabilities": {
            "documentRangeFormattingProvider": true,
            "codeActionProvider": { "codeActionKinds": ["quickfix", "source.organizeImports"] }
        }
    }));
    assert!(capabilities.format_selection);
    assert!(capabilities.organize_imports);

    let capabilities = parse_server_edit_capabilities(&json!({
        "capabilities": {
            "documentRangeFormattingProvider": false,
            "codeActionProvider": { "codeActionKinds": ["quickfix"] }
        }
    }));
    assert!(!capabilities.format_selection);
    assert!(!capabilities.organize_imports);
}

#[tokio::test]
async fn a_replaced_generation_does_not_fail_the_new_generations_requests() {
    let config = LocalLanguageServerConfig {
        command: "unused".into(),
        args: Vec::new(),
        env: Vec::new(),
        cwd: std::path::PathBuf::from("/tmp"),
        project_root_policy: ProjectRootPolicy::Trusted,
        language: LanguageId::new(Language::Rust),
        server: LanguageServerId::new("generation-test"),
        timeouts: LanguageServerTimeoutPolicy {
            initialize: Duration::from_secs(1),
            request: Duration::from_secs(1),
            shutdown: Duration::from_secs(1),
        },
        max_frame_bytes: 1024,
        additional_languages: Vec::new(),
        initialization_options: Value::Null,
    };
    let inner = Arc::new(ProcessInner::new(config));
    let (sender, mut receiver) = oneshot::channel();
    {
        let mut state = inner.state.lock().await;
        state.process_generation = 2;
        state.pending.insert(1, PendingRequest { sender });
    }

    fail_pending(&inner, 1, LanguageServiceError::ProtocolEof).await;
    assert!(matches!(
        receiver.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));

    fail_pending(&inner, 2, LanguageServiceError::ProtocolEof).await;
    assert!(matches!(
        receiver.try_recv(),
        Ok(Err(LanguageServiceError::ProtocolEof))
    ));
}
