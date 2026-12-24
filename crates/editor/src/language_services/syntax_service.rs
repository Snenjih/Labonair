// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The local syntax-derived language provider.

use super::*;

/// A small, real local provider.  It is intentionally explicit about its
/// limits: it does not claim compiler/type-checker knowledge, but derives
/// useful editor behavior from the immutable syntax snapshot.
pub struct SyntaxLanguageService {
    id: LanguageServerId,
    language: LanguageId,
    languages: Vec<LanguageId>,
}

impl SyntaxLanguageService {
    pub fn for_language(language: Language) -> Self {
        Self {
            id: LanguageServerId::new(format!("syntax-{}", language.label().to_ascii_lowercase())),
            language: LanguageId::new(language),
            languages: vec![LanguageId::new(language)],
        }
    }

    fn word_at(snapshot: &BufferSnapshot, position: LspPosition) -> Option<(String, TextRange)> {
        let pos = position.to_position(snapshot);
        let line = snapshot.line(pos.line);
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let at = pos.column.min(chars.len());
        let mut start = at;
        if start == chars.len() && start > 0 {
            start -= 1;
        }
        if start < chars.len() && !is_word(chars[start]) && start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        if start >= chars.len() || !is_word(chars[start]) {
            return None;
        }
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = start;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        let range = TextRange::new(
            snapshot.position_to_byte(Position::new(pos.line, start)),
            snapshot.position_to_byte(Position::new(pos.line, end)),
        );
        Some((chars[start..end].iter().collect(), range))
    }

    fn completion_prefix(snapshot: &BufferSnapshot, position: LspPosition) -> String {
        let pos = position.to_position(snapshot);
        let line = snapshot.line(pos.line);
        let chars: Vec<char> = line.chars().take(pos.column).collect();
        chars
            .iter()
            .rev()
            .copied()
            .take_while(|ch| is_word(*ch))
            .collect::<String>()
            .chars()
            .rev()
            .collect()
    }

    fn diagnostics(
        &self,
        snapshot: &BufferSnapshot,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Diagnostic>, LanguageServiceError> {
        let text = snapshot.text();
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut diagnostics = Vec::new();
        let mut byte = 0;
        let mut in_string = false;
        let mut escaped = false;
        for ch in text.chars() {
            if cancellation.is_cancelled() {
                return Err(LanguageServiceError::Cancelled);
            }
            let len = ch.len_utf8();
            if ch == '"' && !escaped {
                in_string = !in_string;
            }
            if !in_string {
                if matches!(ch, '(' | '[' | '{') {
                    stack.push((ch, byte));
                }
                if matches!(ch, ')' | ']' | '}') {
                    let expected = match ch {
                        ')' => '(',
                        ']' => '[',
                        '}' => '{',
                        _ => unreachable!(),
                    };
                    if stack.last().is_some_and(|(open, _)| *open == expected) {
                        stack.pop();
                    } else {
                        let range = TextRange::new(byte, byte + len);
                        diagnostics.push(self.diagnostic(
                            snapshot,
                            range,
                            DiagnosticSeverity::Error,
                            format!("Unexpected '{ch}'"),
                            "unmatched-delimiter",
                        ));
                    }
                }
            }
            escaped = ch == '\\' && !escaped;
            if ch != '\\' {
                escaped = false;
            }
            byte += len;
        }
        for (open, at) in stack {
            diagnostics.push(self.diagnostic(
                snapshot,
                TextRange::new(at, (at + 1).min(snapshot.byte_len())),
                DiagnosticSeverity::Error,
                format!("Unclosed '{open}'"),
                "unclosed-delimiter",
            ));
        }
        if in_string && self.language.language() == Language::Json {
            let at = snapshot.byte_len().saturating_sub(1);
            diagnostics.push(self.diagnostic(
                snapshot,
                TextRange::new(at, snapshot.byte_len()),
                DiagnosticSeverity::Error,
                "Unclosed string".to_string(),
                "unclosed-string",
            ));
        }
        Ok(diagnostics)
    }

    fn diagnostic(
        &self,
        snapshot: &BufferSnapshot,
        range: TextRange,
        severity: DiagnosticSeverity,
        message: String,
        code: &str,
    ) -> Diagnostic {
        Diagnostic {
            range: LspRange::from_text_range(snapshot, range),
            severity,
            message,
            source: self.id(),
            code: Some(code.to_string()),
        }
    }

    fn identifiers(&self, snapshot: &BufferSnapshot) -> Vec<(String, TextRange)> {
        let text = snapshot.text();
        let bytes = text.as_bytes();
        let mut result = Vec::new();
        let mut start = None;
        for (index, ch) in text.char_indices() {
            if is_word(ch) {
                if start.is_none() {
                    start = Some(index);
                }
            } else if let Some(begin) = start.take() {
                result.push((text[begin..index].to_string(), TextRange::new(begin, index)));
            }
        }
        if let Some(begin) = start {
            result.push((
                text[begin..bytes.len()].to_string(),
                TextRange::new(begin, bytes.len()),
            ));
        }
        result
    }

    fn keywords(&self) -> &'static [&'static str] {
        match self.language.language() {
            Language::Rust => &[
                "fn", "let", "mut", "struct", "enum", "impl", "trait", "pub", "use", "match",
                "async", "await",
            ],
            Language::Python => &[
                "def", "class", "import", "from", "return", "if", "elif", "else", "for", "while",
                "async", "await",
            ],
            Language::Json => &["true", "false", "null"],
            _ => &[],
        }
    }

    fn completion(
        &self,
        snapshot: &BufferSnapshot,
        position: LspPosition,
        cancellation: &CancellationToken,
    ) -> Result<CompletionList, LanguageServiceError> {
        let prefix = Self::completion_prefix(snapshot, position).to_ascii_lowercase();
        let mut labels: BTreeMap<String, CompletionItem> = BTreeMap::new();
        for keyword in self.keywords() {
            if keyword.starts_with(&prefix) {
                labels.insert(
                    (*keyword).to_string(),
                    CompletionItem {
                        label: (*keyword).to_string(),
                        kind: CompletionKind::Keyword,
                        text_format: CompletionTextFormat::PlainText,
                        detail: Some("syntax keyword".to_string()),
                        insert_text: (*keyword).to_string(),
                        text_edit_range: None,
                        filter_text: None,
                        sort_text: Some(format!("0-{keyword}")),
                        documentation: None,
                    },
                );
            }
        }
        for (name, _) in self.identifiers(snapshot) {
            if cancellation.is_cancelled() {
                return Err(LanguageServiceError::Cancelled);
            }
            if name.len() >= prefix.len() && name.to_ascii_lowercase().starts_with(&prefix) {
                let sort_text = format!("1-{}", labels.len());
                labels
                    .entry(name.clone())
                    .or_insert_with(|| CompletionItem {
                        label: name.clone(),
                        kind: CompletionKind::Text,
                        text_format: CompletionTextFormat::PlainText,
                        detail: Some("document symbol".to_string()),
                        insert_text: name,
                        text_edit_range: None,
                        filter_text: None,
                        sort_text: Some(sort_text),
                        documentation: None,
                    });
            }
        }
        let mut items: Vec<_> = labels.into_values().collect();
        items.sort_by(|a, b| {
            a.sort_text
                .as_deref()
                .unwrap_or(&a.label)
                .cmp(b.sort_text.as_deref().unwrap_or(&b.label))
                .then_with(|| a.label.cmp(&b.label))
        });
        Ok(CompletionList {
            items,
            is_incomplete: false,
        })
    }

    fn semantic_tokens(
        &self,
        snapshot: &BufferSnapshot,
        cancellation: &CancellationToken,
    ) -> Result<Vec<SemanticToken>, LanguageServiceError> {
        let mut highlighter = SyntaxHighlighter::new(self.language.language());
        highlighter.update(snapshot, 0..snapshot.byte_len());
        let mut tokens = Vec::new();
        for span in highlighter.spans() {
            if cancellation.is_cancelled() {
                return Err(LanguageServiceError::Cancelled);
            }
            let token_type = match span.kind {
                HighlightKind::Function => "function",
                HighlightKind::Type | HighlightKind::Constructor => "type",
                HighlightKind::Keyword => "keyword",
                HighlightKind::String => "string",
                HighlightKind::Number => "number",
                HighlightKind::Comment => "comment",
                HighlightKind::Constant | HighlightKind::Boolean => "constant",
                HighlightKind::Property => "property",
                _ => continue,
            };
            tokens.push(SemanticToken {
                range: LspRange::from_text_range(snapshot, TextRange::new(span.start, span.end)),
                token_type: token_type.to_string(),
                modifiers: Vec::new(),
            });
        }
        Ok(tokens)
    }

    fn navigation(
        &self,
        snapshot: &BufferSnapshot,
        position: LspPosition,
        references: bool,
    ) -> Vec<NavigationTarget> {
        let Some((word, word_range)) = Self::word_at(snapshot, position) else {
            return Vec::new();
        };
        if references {
            return self
                .identifiers(snapshot)
                .into_iter()
                .filter(|(name, _)| *name == word)
                .map(|(name, range)| NavigationTarget {
                    name,
                    uri: None,
                    range: LspRange::from_text_range(snapshot, range),
                    selection_range: LspRange::from_text_range(snapshot, range),
                })
                .collect();
        }
        document_symbols(self.language.language(), snapshot)
            .into_iter()
            .filter(|symbol| symbol.name == word)
            .map(|symbol| NavigationTarget {
                name: symbol.name,
                uri: None,
                range: LspRange::from_text_range(snapshot, symbol.range),
                selection_range: LspRange::from_text_range(snapshot, symbol.name_range),
            })
            .collect::<Vec<_>>()
            .into_iter()
            .chain(
                (document_symbols(self.language.language(), snapshot).is_empty()).then(|| {
                    NavigationTarget {
                        name: word,
                        uri: None,
                        range: LspRange::from_text_range(snapshot, word_range),
                        selection_range: LspRange::from_text_range(snapshot, word_range),
                    }
                }),
            )
            .collect()
    }

    fn rename(
        &self,
        snapshot: &BufferSnapshot,
        position: LspPosition,
        new_name: String,
    ) -> Vec<Edit> {
        let Some((word, _)) = Self::word_at(snapshot, position) else {
            return Vec::new();
        };
        self.identifiers(snapshot)
            .into_iter()
            .filter(|(name, _)| *name == word)
            .map(|(_, range)| Edit::new(range, &new_name))
            .collect()
    }

    fn code_actions(&self, snapshot: &BufferSnapshot, range: LspRange) -> Vec<CodeAction> {
        let requested = range.to_text_range(snapshot);
        let start_line = snapshot.byte_to_position(requested.start).line;
        let end_line = snapshot.byte_to_position(requested.end).line;
        let mut edits = Vec::new();
        for line in start_line..=end_line.min(snapshot.line_count().saturating_sub(1)) {
            let text = snapshot.line(line);
            let trimmed = text.trim_end_matches([' ', '\t']);
            if trimmed.len() < text.len() {
                edits.push(Edit::new(
                    TextRange::new(
                        snapshot.position_to_byte(Position::new(line, trimmed.chars().count())),
                        snapshot.position_to_byte(Position::new(line, text.chars().count())),
                    ),
                    "",
                ));
            }
        }
        if edits.is_empty() {
            Vec::new()
        } else {
            vec![CodeAction {
                title: "Trim trailing whitespace".to_string(),
                kind: "source.fixAll".to_string(),
                edits,
            }]
        }
    }

    fn folding_ranges(
        &self,
        snapshot: &BufferSnapshot,
        cancellation: &CancellationToken,
    ) -> Vec<FoldingRange> {
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut result = Vec::new();
        for (line, text) in (0..snapshot.line_count()).map(|line| (line, snapshot.line(line))) {
            if cancellation.is_cancelled() {
                return result;
            }
            for ch in text.chars() {
                if matches!(ch, '{' | '[' | '(') {
                    stack.push((ch, line));
                }
                if matches!(ch, '}' | ']' | ')') {
                    if let Some((_, start)) = stack.pop() {
                        if line > start {
                            result.push(FoldingRange {
                                start_line: start,
                                end_line: line,
                                kind: Some("region".to_string()),
                            });
                        }
                    }
                }
            }
        }
        result.sort_by_key(|range| (range.start_line, range.end_line));
        result
    }

    fn formatting(&self, snapshot: &BufferSnapshot, cancellation: &CancellationToken) -> Vec<Edit> {
        self.formatting_in_range(snapshot, None, cancellation)
    }

    fn formatting_in_range(
        &self,
        snapshot: &BufferSnapshot,
        requested: Option<TextRange>,
        cancellation: &CancellationToken,
    ) -> Vec<Edit> {
        let mut edits = Vec::new();
        for line in 0..snapshot.line_count() {
            if cancellation.is_cancelled() {
                return Vec::new();
            }
            let text = snapshot.line(line);
            let trimmed = text.trim_end_matches([' ', '\t']);
            if trimmed.len() < text.len() {
                let edit = Edit::new(
                    TextRange::new(
                        snapshot.position_to_byte(Position::new(line, trimmed.chars().count())),
                        snapshot.position_to_byte(Position::new(line, text.chars().count())),
                    ),
                    "",
                );
                if requested.is_none_or(|range| {
                    !range.is_empty()
                        && edit.range.start >= range.start
                        && edit.range.end <= range.end
                }) {
                    edits.push(edit);
                }
            }
        }
        if requested.is_none() && snapshot.byte_len() > 0 && !snapshot.text().ends_with('\n') {
            edits.push(Edit::new(
                TextRange::new(snapshot.byte_len(), snapshot.byte_len()),
                "\n",
            ));
        }
        edits
    }

    fn organize_imports(
        &self,
        snapshot: &BufferSnapshot,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Edit>, LanguageServiceError> {
        if self.language.language() != Language::Rust {
            return Err(LanguageServiceError::UnsupportedEditCapability(
                LanguageServiceEditCapability::OrganizeImports,
            ));
        }

        let mut edits = Vec::new();
        let mut line = 0;
        while line < snapshot.line_count() {
            if cancellation.is_cancelled() {
                return Err(LanguageServiceError::Cancelled);
            }
            if !is_simple_rust_import(&snapshot.line(line)) {
                line += 1;
                continue;
            }

            let start_line = line;
            let mut imports = Vec::new();
            while line < snapshot.line_count() && is_simple_rust_import(&snapshot.line(line)) {
                if cancellation.is_cancelled() {
                    return Err(LanguageServiceError::Cancelled);
                }
                imports.push(snapshot.line(line));
                line += 1;
            }

            let mut sorted = imports.clone();
            sorted.sort();
            for (offset, (original, replacement)) in imports.iter().zip(sorted).enumerate() {
                if original == &replacement {
                    continue;
                }
                let import_line = start_line + offset;
                edits.push(Edit::new(
                    TextRange::new(
                        snapshot.position_to_byte(Position::new(import_line, 0)),
                        snapshot
                            .position_to_byte(Position::new(import_line, original.chars().count())),
                    ),
                    replacement,
                ));
            }
        }
        Ok(edits)
    }
}

fn is_simple_rust_import(line: &str) -> bool {
    let is_top_level = line.trim_start() == line;
    let is_import = line.starts_with("use ") || line.starts_with("pub use ");
    is_top_level && is_import && line.trim_end().ends_with(';')
}

impl LocalLanguageService for SyntaxLanguageService {
    fn id(&self) -> LanguageServerId {
        self.id.clone()
    }
    fn languages(&self) -> &[LanguageId] {
        &self.languages
    }
    fn capabilities(&self) -> LanguageServiceCapabilities {
        LanguageServiceCapabilities::SYNTAX_DERIVED
    }

    fn edit_capabilities(&self) -> LanguageServiceEditCapabilities {
        LanguageServiceEditCapabilities {
            organize_imports: self.language.language() == Language::Rust,
            ..LanguageServiceEditCapabilities::SYNTAX_DERIVED
        }
    }

    fn request(
        &self,
        snapshot: &BufferSnapshot,
        _version: DocumentVersion,
        request: LanguageServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceResponse, LanguageServiceError> {
        if cancellation.is_cancelled() {
            return Err(LanguageServiceError::Cancelled);
        }
        Ok(match request {
            LanguageServiceRequest::Diagnostics => {
                LanguageServiceResponse::Diagnostics(self.diagnostics(snapshot, cancellation)?)
            }
            LanguageServiceRequest::Completion { position, .. } => {
                LanguageServiceResponse::Completion(self.completion(
                    snapshot,
                    position,
                    cancellation,
                )?)
            }
            LanguageServiceRequest::SignatureHelp { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::SignatureHelp,
                ));
            }
            LanguageServiceRequest::Hover { position } => {
                let hover = Self::word_at(snapshot, position).map(|(word, range)| HoverContent {
                    contents: format!("`{word}` — syntax-derived symbol information"),
                    range: Some(LspRange::from_text_range(snapshot, range)),
                });
                LanguageServiceResponse::Hover(hover)
            }
            LanguageServiceRequest::Definition { position } => {
                LanguageServiceResponse::Definition(self.navigation(snapshot, position, false))
            }
            LanguageServiceRequest::Declaration { position } => {
                LanguageServiceResponse::Definition(self.navigation(snapshot, position, false))
            }
            LanguageServiceRequest::Implementation { position } => {
                LanguageServiceResponse::Definition(self.navigation(snapshot, position, false))
            }
            LanguageServiceRequest::TypeDefinition { position } => {
                LanguageServiceResponse::TypeDefinition(self.navigation(snapshot, position, false))
            }
            LanguageServiceRequest::References { position } => {
                LanguageServiceResponse::References(self.navigation(snapshot, position, true))
            }
            LanguageServiceRequest::PrepareCallHierarchy { .. }
            | LanguageServiceRequest::IncomingCalls { .. }
            | LanguageServiceRequest::OutgoingCalls { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::CallHierarchy,
                ));
            }
            LanguageServiceRequest::CodeLenses => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::CodeLens,
                ));
            }
            LanguageServiceRequest::ResolveCodeLens { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::CodeLensResolve,
                ));
            }
            LanguageServiceRequest::ExecuteCommand { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::ExecuteCommand,
                ));
            }
            LanguageServiceRequest::DocumentLinks => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::DocumentLinks,
                ));
            }
            LanguageServiceRequest::ResolveDocumentLink { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::DocumentLinkResolve,
                ));
            }
            LanguageServiceRequest::Rename { position, new_name } => {
                LanguageServiceResponse::Rename(self.rename(snapshot, position, new_name))
            }
            LanguageServiceRequest::CodeActions { range } => {
                LanguageServiceResponse::CodeActions(self.code_actions(snapshot, range))
            }
            LanguageServiceRequest::SemanticTokens => LanguageServiceResponse::SemanticTokens(
                self.semantic_tokens(snapshot, cancellation)?,
            ),
            LanguageServiceRequest::InlayHints { .. } => {
                LanguageServiceResponse::InlayHints(Vec::new())
            }
            LanguageServiceRequest::DocumentColors => {
                LanguageServiceResponse::DocumentColors(Vec::new())
            }
            LanguageServiceRequest::DocumentSymbols => LanguageServiceResponse::DocumentSymbols(
                document_symbols(self.language.language(), snapshot),
            ),
            LanguageServiceRequest::WorkspaceSymbols { .. } => {
                return Err(LanguageServiceError::UnsupportedCapability(
                    LanguageServiceCapability::WorkspaceSymbols,
                ));
            }
            LanguageServiceRequest::FoldingRanges => {
                LanguageServiceResponse::FoldingRanges(self.folding_ranges(snapshot, cancellation))
            }
            LanguageServiceRequest::Formatting => {
                LanguageServiceResponse::Formatting(self.formatting(snapshot, cancellation))
            }
        })
    }

    fn request_edit(
        &self,
        snapshot: &BufferSnapshot,
        _version: DocumentVersion,
        request: LanguageServiceEditRequest,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceEditResponse, LanguageServiceError> {
        if cancellation.is_cancelled() {
            return Err(LanguageServiceError::Cancelled);
        }
        match request {
            LanguageServiceEditRequest::FormatSelection { range } => Ok(
                LanguageServiceEditResponse::Formatting(self.formatting_in_range(
                    snapshot,
                    Some(range.to_text_range(snapshot)),
                    cancellation,
                )),
            ),
            LanguageServiceEditRequest::OrganizeImports => {
                Ok(LanguageServiceEditResponse::OrganizeImports(
                    self.organize_imports(snapshot, cancellation)?,
                ))
            }
        }
    }
}
