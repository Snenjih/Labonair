// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! JSON-RPC payload construction and parsing for the language server adapter.

use super::*;

pub(super) fn parse_server_capabilities(
    value: &Value,
) -> (LanguageServiceCapabilities, Vec<String>) {
    let capabilities = value.get("capabilities").unwrap_or(&Value::Null);
    let semantic = capabilities.get("semanticTokensProvider");
    let token_types = semantic
        .and_then(|provider| provider.get("legend"))
        .and_then(|legend| legend.get("tokenTypes"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (
        LanguageServiceCapabilities {
            diagnostics: true,
            completion: advertised(capabilities.get("completionProvider")),
            signature_help: advertised(capabilities.get("signatureHelpProvider")),
            hover: advertised(capabilities.get("hoverProvider")),
            definition: advertised(capabilities.get("definitionProvider")),
            declaration: advertised(capabilities.get("declarationProvider")),
            implementation: advertised(capabilities.get("implementationProvider")),
            type_definition: advertised(capabilities.get("typeDefinitionProvider")),
            references: advertised(capabilities.get("referencesProvider")),
            call_hierarchy: advertised(capabilities.get("callHierarchyProvider")),
            code_lens: advertised(capabilities.get("codeLensProvider")),
            code_lens_resolve: capabilities
                .get("codeLensProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            execute_command: advertised(capabilities.get("executeCommandProvider")),
            document_links: advertised(capabilities.get("documentLinkProvider")),
            document_link_resolve: capabilities
                .get("documentLinkProvider")
                .and_then(|provider| provider.get("resolveProvider"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            rename: advertised(capabilities.get("renameProvider")),
            code_actions: advertised(capabilities.get("codeActionProvider")),
            semantic_tokens: semantic.is_some_and(|value| !value.is_null()),
            inlay_hints: advertised(capabilities.get("inlayHintProvider")),
            document_colors: advertised(capabilities.get("colorProvider")),
            document_symbols: advertised(capabilities.get("documentSymbolProvider")),
            workspace_symbols: advertised(capabilities.get("workspaceSymbolProvider")),
            folding_ranges: advertised(capabilities.get("foldingRangeProvider")),
            formatting: advertised(capabilities.get("documentFormattingProvider")),
        },
        token_types,
    )
}

pub(super) fn server_supports_pull_diagnostics(value: &Value) -> bool {
    value
        .get("capabilities")
        .and_then(|capabilities| capabilities.get("diagnosticProvider"))
        .is_some_and(|provider| provider.is_object() && !provider.is_null())
}

pub(super) fn parse_server_edit_capabilities(value: &Value) -> LanguageServiceEditCapabilities {
    let capabilities = value.get("capabilities").unwrap_or(&Value::Null);
    let range_formatting = advertised(capabilities.get("documentRangeFormattingProvider"));
    let organize_imports = match capabilities.get("codeActionProvider") {
        Some(provider) if provider.as_bool() == Some(true) => true,
        Some(provider) if provider.is_object() => provider
            .get("codeActionKinds")
            .and_then(Value::as_array)
            .map(|kinds| {
                kinds.iter().any(|kind| {
                    kind.as_str()
                        .is_some_and(|kind| kind == "source" || kind == "source.organizeImports")
                })
            })
            .unwrap_or(true),
        _ => false,
    };
    LanguageServiceEditCapabilities {
        format_selection: range_formatting,
        organize_imports,
    }
}

pub(super) fn advertised(value: Option<&Value>) -> bool {
    value.is_some_and(|value| value.as_bool().unwrap_or(!value.is_null()))
}

pub(super) fn request_parts(uri: &str, request: &LanguageServiceRequest) -> (&'static str, Value) {
    let text_document = json!({ "uri": uri });
    match request {
        LanguageServiceRequest::Completion { position, trigger } => (
            "textDocument/completion",
            json!({ "textDocument": text_document, "position": position_value(*position), "context": trigger.map(|character| json!({ "triggerKind": 2, "triggerCharacter": character.to_string() })).unwrap_or(json!({ "triggerKind": 1 })) }),
        ),
        LanguageServiceRequest::SignatureHelp { position, trigger } => (
            "textDocument/signatureHelp",
            json!({ "textDocument": text_document, "position": position_value(*position), "context": trigger.map(|character| json!({ "triggerKind": 2, "triggerCharacter": character.to_string() })).unwrap_or(json!({ "triggerKind": 1 })) }),
        ),
        LanguageServiceRequest::Hover { position } => (
            "textDocument/hover",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::Definition { position } => (
            "textDocument/definition",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::Declaration { position } => (
            "textDocument/declaration",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::Implementation { position } => (
            "textDocument/implementation",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::TypeDefinition { position } => (
            "textDocument/typeDefinition",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::References { position } => (
            "textDocument/references",
            json!({ "textDocument": text_document, "position": position_value(*position), "context": { "includeDeclaration": true } }),
        ),
        LanguageServiceRequest::WorkspaceSymbols { query } => {
            ("workspace/symbol", json!({ "query": query }))
        }
        LanguageServiceRequest::PrepareCallHierarchy { position } => (
            "textDocument/prepareCallHierarchy",
            json!({ "textDocument": text_document, "position": position_value(*position) }),
        ),
        LanguageServiceRequest::IncomingCalls { item } => (
            "callHierarchy/incomingCalls",
            json!({ "item": call_hierarchy_item_value(item) }),
        ),
        LanguageServiceRequest::OutgoingCalls { item } => (
            "callHierarchy/outgoingCalls",
            json!({ "item": call_hierarchy_item_value(item) }),
        ),
        LanguageServiceRequest::CodeLenses => (
            "textDocument/codeLens",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::ResolveCodeLens { lens } => {
            ("codeLens/resolve", code_lens_value(lens))
        }
        LanguageServiceRequest::ExecuteCommand { command, arguments } => (
            "workspace/executeCommand",
            json!({ "command": command, "arguments": arguments }),
        ),
        LanguageServiceRequest::DocumentLinks => (
            "textDocument/documentLink",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::ResolveDocumentLink { link } => {
            ("documentLink/resolve", document_link_value(link))
        }
        LanguageServiceRequest::Rename { position, new_name } => (
            "textDocument/rename",
            json!({ "textDocument": text_document, "position": position_value(*position), "newName": new_name }),
        ),
        LanguageServiceRequest::CodeActions { range } => (
            "textDocument/codeAction",
            json!({ "textDocument": text_document, "range": range_value(*range), "context": { "diagnostics": [] } }),
        ),
        LanguageServiceRequest::SemanticTokens => (
            "textDocument/semanticTokens/full",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::InlayHints { range } => (
            "textDocument/inlayHint",
            json!({ "textDocument": text_document, "range": range_value(*range) }),
        ),
        LanguageServiceRequest::DocumentColors => (
            "textDocument/documentColor",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::DocumentSymbols => (
            "textDocument/documentSymbol",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::FoldingRanges => (
            "textDocument/foldingRange",
            json!({ "textDocument": text_document }),
        ),
        LanguageServiceRequest::Formatting => (
            "textDocument/formatting",
            json!({ "textDocument": text_document, "options": FormattingOptions::DEFAULT.to_value() }),
        ),
        LanguageServiceRequest::Diagnostics => ("", Value::Null),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FormattingOptions {
    pub(super) tab_size: usize,
    pub(super) insert_spaces: bool,
}

impl FormattingOptions {
    const DEFAULT: Self = Self {
        tab_size: 4,
        insert_spaces: true,
    };

    pub(super) fn to_value(self) -> Value {
        json!({
            "tabSize": self.tab_size,
            "insertSpaces": self.insert_spaces,
        })
    }
}

pub(super) fn edit_request_parts(
    uri: &str,
    snapshot: &BufferSnapshot,
    request: &LanguageServiceEditRequest,
) -> (&'static str, Value) {
    let text_document = json!({ "uri": uri });
    match request {
        LanguageServiceEditRequest::FormatSelection { range } => (
            "textDocument/rangeFormatting",
            json!({
                "textDocument": text_document,
                "range": range_value(*range),
                "options": FormattingOptions::DEFAULT.to_value(),
            }),
        ),
        LanguageServiceEditRequest::OrganizeImports => (
            "textDocument/codeAction",
            json!({
                "textDocument": text_document,
                "range": range_value(LspRange::from_text_range(snapshot, crate::TextRange::new(0, snapshot.byte_len()))),
                "context": {
                    "diagnostics": [],
                    "only": ["source.organizeImports"],
                },
            }),
        ),
    }
}

pub(super) fn position_value(position: LspPosition) -> Value {
    json!({ "line": position.line, "character": position.character })
}

pub(super) fn range_value(range: LspRange) -> Value {
    json!({ "start": position_value(range.start), "end": position_value(range.end) })
}

/// `file://` URI of a local path, percent-encoded the way servers echo it back.
pub fn file_uri(path: &std::path::Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

pub(super) fn parse_diagnostics(inner: &ProcessInner, value: &Value) -> Vec<Diagnostic> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let range = parse_range(item.get("range")?)?;
            Some(Diagnostic {
                range,
                severity: match item.get("severity").and_then(Value::as_u64).unwrap_or(1) {
                    2 => DiagnosticSeverity::Warning,
                    3 => DiagnosticSeverity::Information,
                    4 => DiagnosticSeverity::Hint,
                    _ => DiagnosticSeverity::Error,
                },
                message: item.get("message")?.as_str()?.to_string(),
                source: inner.config.server.clone(),
                code: item.get("code").map(value_string),
            })
        })
        .collect()
}

pub(super) fn parse_range(value: &Value) -> Option<LspRange> {
    Some(LspRange {
        start: parse_position(value.get("start")?)?,
        end: parse_position(value.get("end")?)?,
    })
}

pub(super) fn parse_position(value: &Value) -> Option<LspPosition> {
    Some(LspPosition {
        line: value.get("line")?.as_u64()? as usize,
        character: value.get("character")?.as_u64()? as usize,
    })
}

pub(super) fn parse_completion(value: &Value) -> CompletionList {
    let (items, incomplete) = if let Some(object) = value.as_object() {
        (
            object
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            object
                .get("isIncomplete")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )
    } else {
        (value.as_array().cloned().unwrap_or_default(), false)
    };
    CompletionList {
        items: items.iter().map(parse_completion_item).collect(),
        is_incomplete: incomplete,
    }
}

pub(super) fn parse_completion_item(value: &Value) -> CompletionItem {
    let label = value_string(value.get("label").unwrap_or(&Value::Null));
    let text_edit = value.get("textEdit");
    CompletionItem {
        insert_text: text_edit
            .and_then(|edit| edit.get("newText"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| {
                value
                    .get("insertText")
                    .and_then(Value::as_str)
                    .unwrap_or(&label)
            })
            .to_string(),
        kind: match value.get("kind").and_then(Value::as_u64).unwrap_or(1) {
            2 | 3 | 23 => CompletionKind::Function,
            4 | 7 | 8 | 9 | 13 | 16 | 17 | 18 | 19 | 20 | 21 | 22 | 25 => CompletionKind::Type,
            5 | 10 => CompletionKind::Field,
            6 | 12 => CompletionKind::Variable,
            14 => CompletionKind::Keyword,
            15 => CompletionKind::Snippet,
            _ => CompletionKind::Text,
        },
        text_format: match value.get("insertTextFormat").and_then(Value::as_u64) {
            Some(2) => CompletionTextFormat::Snippet,
            _ => CompletionTextFormat::PlainText,
        },
        label,
        detail: value
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string),
        text_edit_range: text_edit.and_then(|edit| {
            edit.get("replace")
                .and_then(parse_range)
                .or_else(|| edit.get("range").and_then(parse_range))
        }),
        filter_text: value
            .get("filterText")
            .and_then(Value::as_str)
            .map(str::to_string),
        sort_text: value
            .get("sortText")
            .and_then(Value::as_str)
            .map(str::to_string),
        documentation: value.get("documentation").map(markup_content),
    }
}

pub(super) fn parse_signature_help(value: &Value) -> Option<SignatureHelp> {
    let signature = value.get("signatures")?.as_array()?.first()?;
    Some(SignatureHelp {
        label: signature.get("label")?.as_str()?.to_string(),
        documentation: signature.get("documentation").map(markup_content),
    })
}

pub(super) fn parse_hover(value: &Value) -> Option<HoverContent> {
    if value.is_null() {
        return None;
    }
    Some(HoverContent {
        contents: value
            .get("contents")
            .map(markup_content)
            .unwrap_or_default(),
        range: value.get("range").and_then(parse_range),
    })
}

pub(super) fn markup_content(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_string();
    }
    if let Some(value) = value.get("value").and_then(Value::as_str) {
        return value.to_string();
    }
    if let Some(items) = value.as_array() {
        return items
            .iter()
            .map(markup_content)
            .collect::<Vec<_>>()
            .join("\n");
    }
    value_string(value)
}

pub(super) fn parse_locations(value: &Value) -> Vec<NavigationTarget> {
    let values = value.as_array().cloned().unwrap_or_else(|| {
        if value.is_object() {
            vec![value.clone()]
        } else {
            Vec::new()
        }
    });
    values
        .iter()
        .filter_map(|item| {
            let uri = item
                .get("uri")
                .or_else(|| item.get("targetUri"))
                .and_then(Value::as_str)
                .map(str::to_string)?;
            let range = item
                .get("range")
                .and_then(parse_range)
                .or_else(|| item.get("targetRange").and_then(parse_range))
                .or_else(|| item.get("targetSelectionRange").and_then(parse_range))?;
            let selection_range = item
                .get("selectionRange")
                .and_then(parse_range)
                .or_else(|| item.get("targetSelectionRange").and_then(parse_range))
                .unwrap_or(range);
            Some(NavigationTarget {
                name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("location")
                    .to_string(),
                uri: Some(uri),
                range,
                selection_range,
            })
        })
        .collect()
}

pub(super) fn parse_workspace_symbols(value: &Value) -> Vec<NavigationTarget> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let location = item.get("location")?;
            let uri = location
                .as_str()
                .or_else(|| location.get("uri").and_then(Value::as_str))?
                .to_string();
            let range = location
                .get("range")
                .and_then(parse_range)
                .or_else(|| item.get("range").and_then(parse_range))
                .unwrap_or(LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 0,
                    },
                });
            let name = item.get("name").and_then(Value::as_str).unwrap_or("symbol");
            let name = item
                .get("containerName")
                .and_then(Value::as_str)
                .filter(|container| !container.is_empty())
                .map(|container| format!("{container}::{name}"))
                .unwrap_or_else(|| name.to_string());
            Some(NavigationTarget {
                name,
                uri: Some(uri),
                range,
                selection_range: range,
            })
        })
        .collect()
}

pub(super) fn parse_call_hierarchy_items(value: &Value) -> Vec<CallHierarchyItem> {
    let values = value.as_array().cloned().unwrap_or_else(|| {
        if value.is_object() {
            vec![value.clone()]
        } else {
            Vec::new()
        }
    });
    values
        .iter()
        .filter_map(parse_call_hierarchy_item)
        .collect()
}

pub(super) fn parse_call_hierarchy_calls(
    value: &Value,
    item_field: &str,
) -> Vec<CallHierarchyCall> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|call| {
            let item = parse_call_hierarchy_item(call.get(item_field)?)?;
            let ranges = call
                .get("fromRanges")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(parse_range)
                .collect();
            Some(CallHierarchyCall { item, ranges })
        })
        .collect()
}

pub(super) fn parse_call_hierarchy_item(value: &Value) -> Option<CallHierarchyItem> {
    Some(CallHierarchyItem {
        name: value.get("name")?.as_str()?.to_string(),
        kind: u32::try_from(value.get("kind")?.as_u64()?).ok()?,
        uri: value.get("uri")?.as_str()?.to_string(),
        range: parse_range(value.get("range")?)?,
        selection_range: parse_range(value.get("selectionRange")?)?,
        detail: value
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string),
        tags: value
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter_map(|tag| u32::try_from(tag).ok())
            .collect(),
        data: value.get("data").filter(|data| !data.is_null()).cloned(),
    })
}

pub(super) fn call_hierarchy_item_value(item: &CallHierarchyItem) -> Value {
    let mut value = json!({
        "name": item.name,
        "kind": item.kind,
        "uri": item.uri,
        "range": range_value(item.range),
        "selectionRange": range_value(item.selection_range),
    });
    if let Some(detail) = &item.detail {
        value["detail"] = json!(detail);
    }
    if !item.tags.is_empty() {
        value["tags"] = json!(item.tags);
    }
    if let Some(data) = &item.data {
        value["data"] = data.clone();
    }
    value
}

pub(super) fn parse_code_lenses(value: &Value) -> Vec<CodeLens> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_code_lens)
        .collect()
}

pub(super) fn parse_code_lens(value: &Value) -> Option<CodeLens> {
    let command = value.get("command").and_then(|command| {
        Some(LanguageServiceCommand {
            title: command.get("title")?.as_str()?.to_string(),
            command: command.get("command")?.as_str()?.to_string(),
            arguments: command
                .get("arguments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        })
    });
    Some(CodeLens {
        range: parse_range(value.get("range")?)?,
        command,
        data: value.get("data").filter(|data| !data.is_null()).cloned(),
    })
}

pub(super) fn code_lens_value(lens: &CodeLens) -> Value {
    let mut value = json!({ "range": range_value(lens.range) });
    if let Some(command) = &lens.command {
        value["command"] = json!({
            "title": command.title,
            "command": command.command,
            "arguments": command.arguments,
        });
    }
    if let Some(data) = &lens.data {
        value["data"] = data.clone();
    }
    value
}

pub(super) fn parse_document_links(value: &Value) -> Vec<DocumentLink> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_document_link)
        .collect()
}

pub(super) fn parse_document_link(value: &Value) -> Option<DocumentLink> {
    Some(DocumentLink {
        range: parse_range(value.get("range")?)?,
        target: value
            .get("target")
            .and_then(Value::as_str)
            .map(str::to_string),
        tooltip: value
            .get("tooltip")
            .and_then(Value::as_str)
            .map(str::to_string),
        data: value.get("data").filter(|data| !data.is_null()).cloned(),
    })
}

pub(super) fn document_link_value(link: &DocumentLink) -> Value {
    let mut value = json!({ "range": range_value(link.range) });
    if let Some(target) = &link.target {
        value["target"] = json!(target);
    }
    if let Some(tooltip) = &link.tooltip {
        value["tooltip"] = json!(tooltip);
    }
    if let Some(data) = &link.data {
        value["data"] = data.clone();
    }
    value
}

pub(super) fn parse_workspace_edits(
    uri: &str,
    snapshot: &BufferSnapshot,
    value: &Value,
) -> Vec<Edit> {
    let mut edits = parse_text_edits(
        uri,
        snapshot,
        value
            .get("changes")
            .and_then(|changes| changes.get(uri))
            .unwrap_or(&Value::Null),
    );
    if let Some(changes) = value.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            if change
                .get("uri")
                .or_else(|| {
                    change
                        .get("textDocument")
                        .and_then(|document| document.get("uri"))
                })
                .and_then(Value::as_str)
                == Some(uri)
            {
                edits.extend(parse_text_edits(
                    uri,
                    snapshot,
                    change.get("edits").unwrap_or(&Value::Null),
                ));
            }
        }
    }
    edits
}

pub(super) fn parse_organize_import_edits(
    uri: &str,
    snapshot: &BufferSnapshot,
    value: &Value,
) -> Result<Vec<Edit>, LanguageServiceError> {
    let Some(actions) = value.as_array() else {
        return Ok(Vec::new());
    };
    let mut edits = Vec::new();
    let mut command_only = false;
    for action in actions {
        if let Some(edit) = action.get("edit") {
            edits.extend(parse_workspace_edits(uri, snapshot, edit));
        } else if action.get("command").is_some() {
            command_only = true;
        }
    }
    if edits.is_empty() && command_only {
        return Err(LanguageServiceError::ProviderFailed(
            "organize imports returned a command without a workspace edit".into(),
        ));
    }
    Ok(edits)
}

pub(super) fn parse_text_edits(_uri: &str, snapshot: &BufferSnapshot, value: &Value) -> Vec<Edit> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(Edit::new(
                item.get("range")
                    .and_then(parse_range)?
                    .to_text_range(snapshot),
                item.get("newText")?.as_str()?,
            ))
        })
        .collect()
}

pub(super) fn parse_code_actions(
    uri: &str,
    snapshot: &BufferSnapshot,
    value: &Value,
) -> Vec<CodeAction> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let edits = item
                .get("edit")
                .map(|edit| parse_workspace_edits(uri, snapshot, edit))
                .unwrap_or_default();
            Some(CodeAction {
                title: item.get("title")?.as_str()?.to_string(),
                kind: item
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("quickfix")
                    .to_string(),
                edits,
            })
        })
        .collect()
}

pub(super) fn parse_semantic_tokens(
    snapshot: &BufferSnapshot,
    value: &Value,
    token_types: &[String],
) -> Vec<SemanticToken> {
    let Some(data) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut line = 0usize;
    let mut character = 0usize;
    data.chunks(5)
        .filter_map(|chunk| {
            if chunk.len() != 5 {
                return None;
            }
            let delta_line = chunk[0].as_u64()? as usize;
            let delta_character = chunk[1].as_u64()? as usize;
            let length = chunk[2].as_u64()? as usize;
            line += delta_line;
            character = if delta_line == 0 {
                character + delta_character
            } else {
                delta_character
            };
            let start = LspPosition { line, character };
            let end = LspPosition {
                line,
                character: character + length,
            };
            Some(SemanticToken {
                range: LspRange { start, end },
                token_type: token_types
                    .get(chunk[3].as_u64()? as usize)
                    .cloned()
                    .unwrap_or_else(|| chunk[3].to_string()),
                modifiers: semantic_modifiers(chunk[4].as_u64().unwrap_or(0)),
            })
        })
        .filter(|token| token.range.to_text_range(snapshot).start <= snapshot.byte_len())
        .collect()
}

pub(super) fn parse_inlay_hints(snapshot: &BufferSnapshot, value: &Value) -> Vec<InlayHint> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let position = parse_position(item.get("position")?)?;
            if position.line >= snapshot.line_count()
                || position.character > snapshot.line(position.line).encode_utf16().count()
            {
                return None;
            }
            let label_value = item.get("label")?;
            let label = label_value.as_str().map(str::to_string).or_else(|| {
                label_value.as_array().map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.get("value").and_then(Value::as_str))
                        .collect::<String>()
                })
            })?;
            let position_range = LspRange {
                start: position,
                end: position,
            }
            .to_text_range(snapshot);
            if position_range.start > snapshot.byte_len() {
                return None;
            }
            let tooltip = item.get("tooltip").and_then(|tooltip| {
                tooltip.as_str().map(str::to_string).or_else(|| {
                    tooltip
                        .get("value")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            });
            Some(InlayHint {
                position,
                label,
                kind: match item.get("kind").and_then(Value::as_u64) {
                    Some(1) => InlayHintKind::Type,
                    Some(2) => InlayHintKind::Parameter,
                    _ => InlayHintKind::Other,
                },
                tooltip,
                padding_left: item
                    .get("paddingLeft")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                padding_right: item
                    .get("paddingRight")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

pub(super) fn parse_document_colors(
    snapshot: &BufferSnapshot,
    value: &Value,
) -> Vec<DocumentColor> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let range = parse_range(item.get("range")?)?;
            if range.start.line >= snapshot.line_count() || range.end.line >= snapshot.line_count()
            {
                return None;
            }
            if range.start.character > snapshot.line(range.start.line).encode_utf16().count()
                || range.end.character > snapshot.line(range.end.line).encode_utf16().count()
            {
                return None;
            }

            let value = item.get("color")?;
            let component = |name: &str| -> Option<u8> {
                let value = value.get(name)?.as_f64()?;
                (value.is_finite() && (0.0..=1.0).contains(&value))
                    .then(|| (value * 255.0).round() as u8)
            };
            let color = DocumentColorValue {
                red: component("red")?,
                green: component("green")?,
                blue: component("blue")?,
                alpha: component("alpha")?,
            };
            let source_range = range.to_text_range(snapshot);
            (source_range.start < source_range.end).then_some(DocumentColor { range, color })
        })
        .collect()
}

pub(super) fn semantic_modifiers(mask: u64) -> Vec<String> {
    if mask == 0 {
        Vec::new()
    } else {
        vec![format!("bitmask:{mask}")]
    }
}

pub(super) fn parse_document_symbols(
    snapshot: &BufferSnapshot,
    value: &Value,
) -> Vec<DocumentSymbol> {
    pub(super) fn recurse(
        snapshot: &BufferSnapshot,
        values: &[Value],
        output: &mut Vec<DocumentSymbol>,
    ) {
        for value in values {
            let location = value.get("location").unwrap_or(value);
            let Some(range) = location.get("range").and_then(parse_range) else {
                continue;
            };
            let selection = value
                .get("selectionRange")
                .and_then(parse_range)
                .unwrap_or(range);
            let name = value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("symbol")
                .to_string();
            output.push(DocumentSymbol {
                name,
                kind: symbol_kind(value.get("kind").and_then(Value::as_u64)),
                line: range.start.line,
                range: range.to_text_range(snapshot),
                name_range: selection.to_text_range(snapshot),
            });
            if let Some(children) = value.get("children").and_then(Value::as_array) {
                recurse(snapshot, children, output);
            }
        }
    }
    let values = value.as_array().cloned().unwrap_or_default();
    let mut output = Vec::new();
    recurse(snapshot, &values, &mut output);
    output
}

pub(super) fn symbol_kind(kind: Option<u64>) -> SymbolKind {
    match kind.unwrap_or(0) {
        2 => SymbolKind::Module,
        5 | 6 | 11 => SymbolKind::Class,
        12 | 13 | 23 => SymbolKind::Function,
        9 | 10 => SymbolKind::Constant,
        7 | 8 => SymbolKind::Type,
        _ => SymbolKind::Other,
    }
}

pub(super) fn parse_folding_ranges(value: &Value) -> Vec<FoldingRange> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(FoldingRange {
                start_line: item.get("startLine")?.as_u64()? as usize,
                end_line: item.get("endLine")?.as_u64()? as usize,
                kind: item.get("kind").and_then(Value::as_str).map(str::to_string),
            })
        })
        .collect()
}

pub(super) fn value_string(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|number| number.to_string()))
        .unwrap_or_default()
}
