// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Completion and signature-help interaction of one editor.

use super::super::*;

impl EditorView {
    pub(in crate::editor) fn signature_help_trigger(&self) -> Option<char> {
        let line = self.doc.snapshot().line(self.doc.cursor.line);
        line.chars()
            .nth(self.doc.cursor.column.saturating_sub(1))
            .filter(|character| matches!(character, '(' | ','))
    }

    pub(in crate::editor) fn request_signature_help(
        &mut self,
        trigger: Option<char>,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.open {
            self.lsp.signature_help_state = SignatureHelpUiState::Unavailable(
                "No language service is active for this document.".to_string(),
            );
            self.lsp.signature_help_position = None;
            cx.notify();
            return;
        }
        let position = self.current_lsp_position();
        self.lsp.signature_help_state = SignatureHelpUiState::Loading;
        self.lsp.signature_help_position = Some(position);
        self.request_language_service(
            LanguageServiceRequest::SignatureHelp { position, trigger },
            cx,
        );
    }

    pub(in crate::editor) fn move_completion_selection(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let item_count = self
            .lsp
            .state
            .snapshot()
            .completion
            .map(|list| list.items.len().min(MAX_COMPLETION_ITEMS))
            .unwrap_or(0);
        if item_count == 0 {
            return;
        }
        self.lsp.completion_selected =
            next_completion_selection(self.lsp.completion_selected, item_count, delta);
        cx.notify();
    }

    pub(in crate::editor) fn dismiss_completion(&mut self) {
        self.lsp.completion_visible = false;
        self.lsp.completion_selected = 0;
        self.lsp.completion_request_serial = None;
        self.lsp.completion_position = None;
    }

    pub(in crate::editor) fn dismiss_language_popovers(&mut self) {
        self.dismiss_completion();
        self.lsp.signature_help_state = SignatureHelpUiState::Hidden;
        self.lsp.signature_help_request_serial = None;
        self.lsp.signature_help_position = None;
    }

    pub(in crate::editor) fn apply_completion_item(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let state = self.lsp.state.snapshot();
        let current_version = DocumentVersion::from_revision(self.editor_revision());
        if state.version != current_version
            || state.generation != self.lsp.generation
            || self.lsp.completion_position != Some(self.current_lsp_position())
        {
            self.dismiss_completion();
            return;
        }
        let Some(item) = state
            .completion
            .and_then(|list| list.items.get(index).cloned())
        else {
            self.dismiss_completion();
            return;
        };
        let snapshot = self.doc.snapshot();
        let range = if let Some(lsp_range) = item.text_edit_range {
            let range = lsp_range.to_text_range(&snapshot);
            if labonair_editor::LspRange::from_text_range(&snapshot, range) != lsp_range {
                self.dismiss_completion();
                return;
            }
            range
        } else {
            completion_range(&self.doc, &snapshot)
        };
        if range.start > range.end || range.end > snapshot.byte_len() {
            self.dismiss_completion();
            return;
        }
        let before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let selections = self.doc.selection_set();
        let applied = if item.text_format == labonair_editor::CompletionTextFormat::Snippet {
            let snippet = parse_completion_snippet(&self.doc, &item.insert_text);
            self.doc.apply_snippet(range, snippet)
        } else {
            self.doc.apply_edits(
                vec![Edit::new(range, item.insert_text)],
                selections.clone(),
                labonair_editor::EditSource::Completion,
                Some("Completion".to_string()),
            )
        };
        if applied {
            self.dismiss_completion();
            self.finish_command(before, dirty_before, self.doc.selection_set(), true, cx);
        }
    }

    pub(in crate::editor) fn apply_code_action(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(action) = self
            .lsp
            .code_actions
            .as_ref()
            .and_then(|actions| actions.get(index))
            .cloned()
        else {
            self.lsp.code_actions = None;
            return;
        };
        self.lsp.code_actions = None;
        self.apply_service_edits(action.edits, cx);
    }

    pub(in crate::editor) fn schedule_completion(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.completion() {
            return;
        }
        let delay = self.prefs.autocomplete_debounce_ms();
        self.lsp.completion_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(u64::from(delay)))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.completion_request = None;
                this.request_language_service(
                    LanguageServiceRequest::Completion {
                        position: this.current_lsp_position(),
                        trigger: None,
                    },
                    cx,
                );
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn completion_accepts_selected_item_and_cancel_clears_selection(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("completion.txt".into(), "pr", 1);
                v.doc.move_caret(Motion::DocEnd, false);
                v.lsp.generation = 1;
                let version = DocumentVersion::from_revision(v.editor_revision());
                v.lsp.state.set_document_generation(version, 1);
                assert!(v.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![
                                labonair_editor::CompletionItem {
                                    label: "print".into(),
                                    kind: labonair_editor::CompletionKind::Function,
                                    text_format: labonair_editor::CompletionTextFormat::PlainText,
                                    detail: None,
                                    insert_text: "print".into(),
                                    text_edit_range: None,
                                    filter_text: None,
                                    sort_text: None,
                                    documentation: None,
                                },
                                labonair_editor::CompletionItem {
                                    label: "println".into(),
                                    kind: labonair_editor::CompletionKind::Function,
                                    text_format: labonair_editor::CompletionTextFormat::PlainText,
                                    detail: None,
                                    insert_text: "println".into(),
                                    text_edit_range: None,
                                    filter_text: None,
                                    sort_text: None,
                                    documentation: None,
                                },
                            ],
                            is_incomplete: false,
                        },
                    )),
                }));
                v.lsp.completion_visible = true;
                v.lsp.completion_position = Some(v.current_lsp_position());
                v.lsp.completion_selected = 1;
                v.apply_completion_item(v.lsp.completion_selected, cx);
                assert_eq!(v.doc.text(), "println");

                v.lsp.completion_visible = true;
                v.lsp.completion_selected = 1;
                v.dismiss_completion();
                assert!(!v.lsp.completion_visible);
                assert_eq!(v.lsp.completion_selected, 0);
                assert!(v.lsp.completion_position.is_none());
            });
        });
    }

    #[gpui::test]
    fn completion_snippets_replace_text_and_navigate_tabstops(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("completion.rs".into(), "pr", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state.set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "print".into(),
                                kind: labonair_editor::CompletionKind::Snippet,
                                text_format: labonair_editor::CompletionTextFormat::Snippet,
                                detail: None,
                                insert_text: "print_${1:arg}(${2:value})$0".into(),
                                text_edit_range: None,
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());
                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "print_arg(value)");
                assert_eq!(view.doc.selected_text().as_deref(), Some("arg"));
                let context = view.keymap_context();
                assert!(key_context_matches(&context, "EditorSnippetNext"));
                assert!(!key_context_matches(&context, "EditorSnippetPrevious"));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::NEXT_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text().as_deref(), Some("value"));
                assert!(key_context_matches(
                    &view.keymap_context(),
                    "EditorSnippetNext"
                ));
                assert!(key_context_matches(
                    &view.keymap_context(),
                    "EditorSnippetPrevious"
                ));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::NEXT_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text(), None);
                let context = view.keymap_context();
                assert!(!key_context_matches(&context, "EditorSnippetNext"));
                assert!(key_context_matches(&context, "EditorSnippetPrevious"));

                assert!(view.dispatch_registered_command(
                    labonair_editor::command_ids::PREVIOUS_SNIPPET_TABSTOP,
                    cx,
                ));
                assert_eq!(view.doc.selected_text().as_deref(), Some("value"));
            });
        });
    }

    #[gpui::test]
    fn completion_uses_lsp_edit_range_and_respects_plain_text_format(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("completion.rs".into(), "object.field", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state.set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "literal".into(),
                                kind: labonair_editor::CompletionKind::Text,
                                text_format: labonair_editor::CompletionTextFormat::PlainText,
                                detail: None,
                                insert_text: "${1:name}".into(),
                                text_edit_range: Some(labonair_editor::LspRange {
                                    start: LspPosition {
                                        line: 0,
                                        character: 0,
                                    },
                                    end: LspPosition {
                                        line: 0,
                                        character: 12,
                                    },
                                }),
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());

                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "${1:name}");
                assert_eq!(view.doc.selected_text(), None);
            });
        });
    }

    #[gpui::test]
    fn completion_snippets_expand_file_and_cursor_variables(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("src/main.rs".into(), "let value = word", 1);
                view.doc.move_caret(Motion::DocEnd, false);
                view.lsp.generation = 1;
                let version = DocumentVersion::from_revision(view.editor_revision());
                view.lsp.state
                    .set_document_generation(version, 1);
                assert!(view.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation: 1,
                    response: Ok(LanguageServiceResponse::Completion(
                        labonair_editor::CompletionList {
                            items: vec![labonair_editor::CompletionItem {
                                label: "contextual snippet".into(),
                                kind: labonair_editor::CompletionKind::Snippet,
                                text_format: labonair_editor::CompletionTextFormat::Snippet,
                                detail: None,
                                insert_text: "${TM_FILENAME_BASE}:${TM_CURRENT_WORD}:${TM_LINE_NUMBER}:${1:arg}".into(),
                                text_edit_range: None,
                                filter_text: None,
                                sort_text: None,
                                documentation: None,
                            }],
                            is_incomplete: false,
                        },
                    )),
                }));
                view.lsp.completion_visible = true;
                view.lsp.completion_position = Some(view.current_lsp_position());

                view.apply_completion_item(0, cx);

                assert_eq!(view.doc.text(), "let value = main:word:1:arg");
                assert_eq!(view.doc.selected_text().as_deref(), Some("arg"));
            });
        });
    }
}
