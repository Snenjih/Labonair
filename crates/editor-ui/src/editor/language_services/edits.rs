// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rename, workspace-symbol input and service-edit application of one editor.

use super::super::*;

impl EditorView {
    pub(in crate::editor) fn submit_rename(&mut self, new_name: String, cx: &mut Context<Self>) {
        let new_name = new_name.trim().to_string();
        self.lsp.rename_requested = false;
        self.lsp.rename_input = None;
        if new_name.is_empty() {
            cx.notify();
            return;
        }
        self.request_language_service(
            LanguageServiceRequest::Rename {
                position: self.current_lsp_position(),
                new_name,
            },
            cx,
        );
    }

    pub(in crate::editor) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.lsp.rename_requested = false;
        self.lsp.rename_input = None;
        cx.notify();
    }

    pub(in crate::editor) fn submit_workspace_symbol_query(
        &mut self,
        query: &str,
        cx: &mut Context<Self>,
    ) {
        self.lsp.workspace_symbol_requested = false;
        self.lsp.workspace_symbol_input = None;
        let query = query.trim();
        if query.is_empty() {
            notify_info(
                cx,
                "Workspace Symbols",
                "Enter a symbol name to search the project.",
            );
            cx.notify();
            return;
        }
        self.lsp.navigation_results = None;
        self.lsp.project_diagnostics = None;
        self.lsp.navigation_results_title = "Workspace Symbols".into();
        self.lsp.navigation_results_selected = 0;
        self.lsp.navigation_result_direct = false;
        self.lsp.navigation_request_serial = None;
        self.lsp.navigation_position = None;
        self.request_language_service(
            LanguageServiceRequest::WorkspaceSymbols {
                query: query.to_string(),
            },
            cx,
        );
    }

    pub(in crate::editor) fn cancel_workspace_symbol_query(&mut self, cx: &mut Context<Self>) {
        self.lsp.workspace_symbol_requested = false;
        self.lsp.workspace_symbol_input = None;
        cx.notify();
    }

    pub(in crate::editor) fn ensure_rename_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.rename_requested || self.lsp.rename_input.is_some() {
            return;
        }
        let snapshot = self.doc.snapshot();
        let seed = snapshot.text_range(completion_range(&self.doc, &snapshot));
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("New symbol name")
                .default_value(seed)
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let value = input.read(cx).value().to_string();
                    view.update(cx, |this, cx| this.submit_rename(value, cx));
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.lsp.rename_input = Some(input);
    }

    pub(in crate::editor) fn ensure_workspace_symbol_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.workspace_symbol_requested || self.lsp.workspace_symbol_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("Symbol name")
                .default_value("")
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let query = input.read(cx).value().to_string();
                    view.update(cx, |this, cx| {
                        this.submit_workspace_symbol_query(&query, cx)
                    });
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.lsp.workspace_symbol_input = Some(input);
    }

    pub(in crate::editor) fn apply_service_edits(
        &mut self,
        edits: Vec<Edit>,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let selections_before = self.doc.selection_set();
        if self.doc.apply_edits(
            edits.clone(),
            selections_before.clone(),
            labonair_editor::EditSource::Format,
            Some("Language service edit".to_string()),
        ) {
            self.finish_command(revision_before, dirty_before, selections_before, true, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn workspace_symbol_command_opens_the_editor_input(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(!this.lsp.workspace_symbol_requested);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::GO_TO_WORKSPACE_SYMBOL,
                    cx
                ));
                assert!(this.lsp.workspace_symbol_requested);
            });
        });
    }

    #[gpui::test]
    fn workspace_symbol_results_are_discarded_after_search_cancellation(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.lsp.workspace_symbols_request_serial = Some(9);
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    9,
                    None,
                ));
                this.lsp.workspace_symbols_request_serial = None;
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::WorkspaceSymbols,
                    9,
                    None,
                ));
            });
        });
    }
}
