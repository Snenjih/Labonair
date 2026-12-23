// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Call hierarchy and the navigation-result picker of one editor.

use super::super::*;

impl EditorView {
    pub(in crate::editor) fn start_call_hierarchy(&mut self, cx: &mut Context<Self>) {
        self.lsp.call_hierarchy_open = true;
        self.lsp.call_hierarchy_loading = true;
        self.lsp.call_hierarchy_root = None;
        self.lsp.call_hierarchy_calls.clear();
        self.lsp.call_hierarchy_direction = CallHierarchyDirection::Incoming;
        self.request_language_service(
            LanguageServiceRequest::PrepareCallHierarchy {
                position: self.current_lsp_position(),
            },
            cx,
        );
        cx.notify();
    }

    pub(in crate::editor) fn request_navigation(
        &mut self,
        request: LanguageServiceRequest,
        title: &str,
        direct_single_result: bool,
        cx: &mut Context<Self>,
    ) {
        self.lsp.workspace_symbols_request_serial = None;
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        self.lsp.navigation_results_title = title.to_string();
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_result_direct = direct_single_result;
        self.request_language_service(request, cx);
    }

    pub(in crate::editor) fn execute_code_lens(
        &mut self,
        command: LanguageServiceCommand,
        cx: &mut Context<Self>,
    ) {
        self.request_language_service(
            LanguageServiceRequest::ExecuteCommand {
                command: command.command,
                arguments: command.arguments,
            },
            cx,
        );
    }

    pub(in crate::editor) fn toggle_call_hierarchy_direction(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.lsp.call_hierarchy_root.clone() else {
            self.start_call_hierarchy(cx);
            return;
        };
        self.lsp.call_hierarchy_direction = match self.lsp.call_hierarchy_direction {
            CallHierarchyDirection::Incoming => CallHierarchyDirection::Outgoing,
            CallHierarchyDirection::Outgoing => CallHierarchyDirection::Incoming,
        };
        self.lsp.call_hierarchy_open = true;
        self.lsp.call_hierarchy_loading = true;
        self.lsp.call_hierarchy_calls.clear();
        let request = match self.lsp.call_hierarchy_direction {
            CallHierarchyDirection::Incoming => LanguageServiceRequest::IncomingCalls { item },
            CallHierarchyDirection::Outgoing => LanguageServiceRequest::OutgoingCalls { item },
        };
        self.request_language_service(request, cx);
        cx.notify();
    }

    pub(in crate::editor) fn present_navigation_results(
        &mut self,
        targets: Vec<NavigationTarget>,
        direct_single_result: bool,
        cx: &mut Context<Self>,
    ) {
        self.lsp.project_diagnostics = None;
        if targets.is_empty() {
            self.lsp.navigation_results = None;
            notify_info(
                cx,
                &self.lsp.navigation_results_title,
                "No locations were found.",
            );
            return;
        }
        if direct_single_result && targets.len() == 1 {
            let target = &targets[0];
            let is_current_document = target
                .uri
                .as_deref()
                .is_none_or(|uri| self.lsp.uri.as_deref() == Some(uri));
            if is_current_document {
                self.goto_lsp_position(target.selection_range.start, cx);
                return;
            }
        }
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_results = Some(targets);
        cx.notify();
    }

    pub(in crate::editor) fn move_navigation_result_selection(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(targets) = &self.lsp.navigation_results else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        self.lsp.navigation_results_selected = if delta < 0 {
            if self.lsp.navigation_results_selected == 0 {
                count - 1
            } else {
                self.lsp.navigation_results_selected - 1
            }
        } else {
            (self.lsp.navigation_results_selected + 1) % count
        };
        cx.notify();
    }

    pub(in crate::editor) fn select_navigation_result(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self
            .lsp
            .navigation_results
            .as_ref()
            .and_then(|targets| targets.get(index))
            .cloned()
        else {
            return;
        };
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        let target_uri = target.uri.clone().or_else(|| self.lsp.uri.clone());
        if target_uri.as_deref() == self.lsp.uri.as_deref() {
            self.goto_lsp_position(target.selection_range.start, cx);
        } else if let (Some(uri), Some(navigate)) =
            (target_uri, self.lsp.call_hierarchy_navigator.clone())
        {
            navigate(uri, target.selection_range.start, window, cx);
        } else {
            notify_info(
                cx,
                &self.lsp.navigation_results_title,
                "This location cannot be opened from the current workspace.",
            );
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn call_hierarchy_commands_open_a_contextual_picker(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("main.rs".into(), "fn main() {}", 1);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::SHOW_INCOMING_CALLS,
                    cx
                ));
                assert!(this.lsp.call_hierarchy_open);
                assert_eq!(
                    this.lsp.call_hierarchy_direction,
                    CallHierarchyDirection::Incoming
                );
                assert!(key_context_matches(
                    &this.keymap_context(),
                    "CallHierarchyPicker"
                ));
            });
        });
    }

    #[gpui::test]
    fn call_hierarchy_rows_keep_typed_targets_and_utf16_navigation(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("main.rs".into(), "a😀bc\n", 1);
                let position = LspPosition {
                    line: 0,
                    character: 3,
                };
                this.goto_lsp_position(position, cx);
                assert_eq!(this.cursor_position(), Position::new(0, 2));

                let item = CallHierarchyItem {
                    name: "caller".into(),
                    kind: 12,
                    uri: "file:///repo/caller.rs".into(),
                    range: LspRange {
                        start: position,
                        end: position,
                    },
                    selection_range: LspRange {
                        start: position,
                        end: position,
                    },
                    detail: Some("crate::caller".into()),
                    tags: Vec::new(),
                    data: None,
                };
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::CallHierarchyCalls(vec![
                        CallHierarchyCall {
                            item: item.clone(),
                            ranges: vec![item.selection_range],
                        },
                    ])),
                    LanguageServiceRequestSlot::CallHierarchy,
                    cx,
                );
                assert!(!this.lsp.call_hierarchy_loading);
                assert_eq!(this.lsp.call_hierarchy_calls[0].item.name, "caller");
                assert_eq!(
                    this.lsp.call_hierarchy_calls[0].item.uri,
                    "file:///repo/caller.rs"
                );
            });
        });
    }

    #[gpui::test]
    fn type_definition_response_moves_to_the_server_target(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                let position = LspPosition {
                    line: 0,
                    character: 7,
                };
                let target = labonair_editor::NavigationTarget {
                    name: "Widget".into(),
                    uri: None,
                    range: LspRange {
                        start: position,
                        end: LspPosition {
                            line: 0,
                            character: 13,
                        },
                    },
                    selection_range: LspRange {
                        start: position,
                        end: LspPosition {
                            line: 0,
                            character: 13,
                        },
                    },
                };
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::TypeDefinition(vec![target])),
                    LanguageServiceRequestSlot::TypeDefinition,
                    cx,
                );
                assert_eq!(this.doc.cursor, Position::new(0, 7));
            });
        });
    }

    #[gpui::test]
    fn references_keep_all_targets_until_the_user_selects_one(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                this.lsp.uri = Some("file:///workspace/test.rs".into());
                let target = |uri: &str, line| NavigationTarget {
                    name: "Widget".into(),
                    uri: Some(uri.into()),
                    range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 5 },
                    },
                    selection_range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 5 },
                    },
                };
                let cursor = this.doc.cursor;
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::References(vec![
                        target("file:///workspace/a.rs", 2),
                        target("file:///workspace/b.rs", 8),
                    ])),
                    LanguageServiceRequestSlot::Navigation,
                    cx,
                );
                assert_eq!(this.doc.cursor, cursor);
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert_eq!(this.lsp.navigation_results_selected, 0);
                this.move_navigation_result_selection(1, cx);
                assert_eq!(this.lsp.navigation_results_selected, 1);
            });
        });
    }

    #[gpui::test]
    fn workspace_symbol_response_uses_the_cross_file_navigation_picker(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;\n", 1);
                this.lsp.uri = Some("file:///workspace/test.rs".into());
                let target = |uri: &str, line| NavigationTarget {
                    name: "Widget".into(),
                    uri: Some(uri.into()),
                    range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 6 },
                    },
                    selection_range: LspRange {
                        start: LspPosition { line, character: 0 },
                        end: LspPosition { line, character: 6 },
                    },
                };
                this.lsp.navigation_results_title = "Workspace Symbols".into();
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::WorkspaceSymbols(vec![
                        target("file:///workspace/a.rs", 2),
                        target("file:///workspace/b.rs", 8),
                    ])),
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    cx,
                );
                assert_eq!(this.lsp.navigation_results_title, "Workspace Symbols");
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert_eq!(this.lsp.navigation_results_selected, 0);
                this.move_navigation_result_selection(1, cx);
                assert_eq!(this.lsp.navigation_results_selected, 1);
            });
        });
    }

    #[gpui::test]
    fn navigation_response_is_discarded_after_the_caret_moves(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "struct Widget;", 1);
                let position = this.current_lsp_position();
                this.lsp.navigation_request_serial = Some(4);
                this.lsp.navigation_position = Some(position);
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::Navigation,
                    4,
                    Some(position),
                ));

                this.doc.set_caret(Position::new(0, 1), false);
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::Navigation,
                    4,
                    Some(position),
                ));
            });
        });
    }
}
