// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Popovers, dialogs and status rendering for language-service results.

use super::*;

impl EditorView {
    /// Local editor status for an explicitly injected language server. Syntax
    /// fallback remains quiet so opening ordinary files does not add chrome.
    pub(super) fn render_language_service_status(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = &self.lsp.snapshot;
        let (severity, message) = match (status.source, status.status) {
            (
                LanguageServiceRuntimeSource::LocalProcess,
                LanguageServiceRuntimeStatus::Starting,
            ) => (
                Severity::Info,
                "Starting local language service…".to_string(),
            ),
            (LanguageServiceRuntimeSource::LocalProcess, LanguageServiceRuntimeStatus::Running) => {
                (
                    Severity::Info,
                    format!("{} language service active", status.server.as_str()),
                )
            }
            (_, LanguageServiceRuntimeStatus::Crashed) => (
                Severity::Warning,
                format!(
                    "{} unavailable; using syntax fallback{}",
                    status.server.as_str(),
                    status
                        .detail
                        .as_deref()
                        .map(|detail| format!(": {detail}"))
                        .unwrap_or_default()
                ),
            ),
            _ => return None,
        };
        Some(
            banner(severity, Palette::from_theme(self.theme.read(cx)))
                .child(SharedString::from(message))
                .into_any_element(),
        )
    }

    pub(super) fn render_diagnostics_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let anchor = self.diagnostics_menu_anchor?;
        let snapshot = self.doc.snapshot();
        if self.lsp.diagnostics_revision != Some(snapshot.revision()) {
            return None;
        }

        let mut diagnostics = if self.diagnostics_enabled() {
            self.lsp.state.snapshot().diagnostics
        } else {
            Vec::new()
        };
        diagnostics.sort_by_key(|diagnostic| {
            let position = diagnostic.range.start.to_position(&snapshot);
            (position.line, position.column, diagnostic.severity)
        });
        let total = diagnostics.len();
        let editor = cx.entity();
        let project_editor = editor.clone();
        let mut items = vec![
            MenuItem::new("editor-project-diagnostics", "Project Diagnostics")
                .detail("Show diagnostics from open editor buffers")
                .on_click(move |_, _window, app| {
                    project_editor.update(app, |this, cx| {
                        this.diagnostics_menu_anchor = None;
                        this.show_diagnostics(cx);
                    });
                }),
            MenuItem::label(format!("{total} document diagnostics")),
        ];
        if !self.diagnostics_enabled() {
            items.push(MenuItem::label("Document diagnostics are hidden."));
        } else if total == 0 {
            items.push(MenuItem::label("No diagnostics for the current document."));
        } else {
            for (index, diagnostic) in diagnostics.into_iter().take(100).enumerate() {
                let (label, detail) = diagnostic_menu_labels(&diagnostic, &snapshot);
                let item_editor = editor.clone();
                items.push(
                    MenuItem::new(format!("editor-diagnostic-{index}"), label)
                        .detail(detail)
                        .on_click(move |_, _window, app| {
                            item_editor.update(app, |this, cx| {
                                this.diagnostics_menu_anchor = None;
                                let snapshot = this.doc.snapshot();
                                if this.lsp.diagnostics_revision != Some(snapshot.revision()) {
                                    return;
                                }
                                let position = diagnostic.range.start.to_position(&snapshot);
                                this.doc.set_caret(position, false);
                                this.ensure_cursor_visible(cx);
                                cx.emit(EditorEvent::Changed);
                                cx.notify();
                            });
                        }),
                );
            }
            if total > 100 {
                items.push(MenuItem::label(format!("Showing 100 of {total}")));
            }
        }

        let dismiss_editor = editor;
        let dismiss = move |_window: &mut Window, app: &mut App| {
            dismiss_editor.update(app, |this, cx| {
                this.diagnostics_menu_anchor = None;
                cx.notify();
            });
        };
        Some(popover_menu(anchor, palette, dismiss, items))
    }

    pub(super) fn render_language_service_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.lsp.state.snapshot();
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let mut overlay = div()
            .absolute()
            .top(px(12.0))
            .right(px(92.0))
            .w(px(360.0))
            .max_h(px(360.0))
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow());
        let mut shown = false;
        if self.lsp.completion_visible && self.prefs.completion() {
            if let Some(list) = state.completion.clone() {
                if !list.items.is_empty() {
                    shown = true;
                    let visible_count = list.items.len().min(MAX_COMPLETION_ITEMS);
                    let selected = self.lsp.completion_selected.min(visible_count - 1);
                    let rows =
                        list.items
                            .iter()
                            .enumerate()
                            .take(visible_count)
                            .map(|(index, item)| {
                                let label = item.label.clone();
                                let detail = item.detail.clone().unwrap_or_default();
                                let kind = completion_kind_label(item.kind);
                                let mut content = div().flex().flex_col().min_w_0().flex_1().child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .child(SharedString::from(label)),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                                .text_color(palette.muted)
                                                .child(SharedString::from(kind)),
                                        ),
                                );
                                if !detail.is_empty() {
                                    content = content.child(
                                        div()
                                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                            .text_color(palette.muted)
                                            .overflow_hidden()
                                            .child(SharedString::from(detail)),
                                    );
                                }
                                ListItem::new(("editor-completion-item", index), palette)
                                    .selected(index == selected)
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _window, cx| {
                                            this.apply_completion_item(index, cx);
                                        },
                                    ))
                                    .child(content)
                            });
                    overlay = overlay
                        .child(labonair_ui_kit::list_header("Completion", palette.muted))
                        .child(
                            div()
                                .id("editor-completion-list")
                                .max_h(px(240.0))
                                .overflow_y_scroll()
                                .children(rows),
                        );
                    if let Some(documentation) = list
                        .items
                        .get(selected)
                        .and_then(|item| item.documentation.clone())
                        .filter(|documentation| !documentation.is_empty())
                    {
                        overlay = overlay.child(
                            div()
                                .id("editor-completion-documentation")
                                .max_h(px(64.0))
                                .overflow_y_scroll()
                                .whitespace_normal()
                                .px_2()
                                .py_1()
                                .border_t_1()
                                .border_color(palette.border)
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(palette.muted)
                                .child(SharedString::from(documentation)),
                        );
                    }
                    if list.items.len() > visible_count || list.is_incomplete {
                        overlay = overlay.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(palette.muted)
                                .child(SharedString::from(format!(
                                    "Showing {visible_count} of {} completion items",
                                    list.items.len()
                                ))),
                        );
                    }
                }
            }
        }
        if let Some(targets) = self.lsp.navigation_results.as_ref() {
            shown = true;
            let is_project_diagnostics = self.lsp.project_diagnostics.is_some();
            let selected = self
                .lsp
                .navigation_results_selected
                .min(targets.len().saturating_sub(1));
            let rows = targets.iter().enumerate().take(100).map(|(index, target)| {
                let label = navigation_target_label(target);
                ListItem::new(("editor-navigation-result", index), palette)
                    .selected(index == selected)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select_navigation_result(index, window, cx);
                    }))
                    .child(SharedString::from(label))
            });
            let mut header = div()
                .flex()
                .items_center()
                .justify_between()
                .px_2()
                .py_1()
                .child(labonair_ui_kit::list_header(
                    self.lsp.navigation_results_title.clone(),
                    palette.muted,
                ));
            if is_project_diagnostics {
                let warning_label = if self.lsp.project_diagnostics_show_warnings {
                    "Warnings: on"
                } else {
                    "Warnings: off"
                };
                header = header.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            button(
                                "editor-project-diagnostics-warnings",
                                palette,
                                ButtonVariant::Subtle,
                                ButtonSize::Xs,
                            )
                            .child(warning_label)
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.toggle_project_diagnostic_warnings(cx);
                                },
                            )),
                        )
                        .child(
                            button(
                                "editor-project-diagnostics-refresh",
                                palette,
                                ButtonVariant::Subtle,
                                ButtonSize::Xs,
                            )
                            .child("Refresh")
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.request_project_diagnostic_refresh(cx);
                                },
                            )),
                        ),
                );
            }
            header = header.child(
                button(
                    "editor-navigation-results-close",
                    palette,
                    ButtonVariant::Subtle,
                    ButtonSize::Xs,
                )
                .child("Close")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.lsp.navigation_results = None;
                    this.lsp.project_diagnostics = None;
                    cx.notify();
                })),
            );
            let mut results_list = div()
                .id("editor-navigation-results-list")
                .max_h(px(240.0))
                .overflow_y_scroll();
            if targets.is_empty() && is_project_diagnostics {
                let empty_message = if self.lsp.project_diagnostics_show_warnings {
                    "No problems in open editor buffers."
                } else {
                    "No errors in open editor buffers. Turn warnings on to include warnings."
                };
                results_list = results_list.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                        .text_color(palette.muted)
                        .child(empty_message),
                );
            } else {
                results_list = results_list.children(rows);
            }
            overlay = overlay.child(header).child(results_list).child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.muted)
                    .child("↑ ↓ to choose · Enter to open · Esc to close"),
            );
        }
        if self.lsp.call_hierarchy_open {
            shown = true;
            let direction_label = match self.lsp.call_hierarchy_direction {
                CallHierarchyDirection::Incoming => "Incoming calls",
                CallHierarchyDirection::Outgoing => "Outgoing calls",
            };
            let toggle_label = match self.lsp.call_hierarchy_direction {
                CallHierarchyDirection::Incoming => "Show outgoing",
                CallHierarchyDirection::Outgoing => "Show incoming",
            };
            let root_label = self
                .lsp
                .call_hierarchy_root
                .as_ref()
                .map(|item| item.name.as_str())
                .unwrap_or("Call hierarchy");
            let header = div()
                .flex()
                .items_center()
                .gap_1()
                .child(labonair_ui_kit::list_header(
                    format!("{direction_label} · {root_label}"),
                    palette.muted,
                ))
                .child(
                    button(
                        "editor-call-hierarchy-toggle-direction",
                        palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .child(toggle_label)
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.toggle_call_hierarchy_direction(cx);
                        },
                    )),
                )
                .child(
                    button(
                        "editor-call-hierarchy-close",
                        palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .child("Close")
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.lsp.call_hierarchy_open = false;
                            cx.notify();
                        },
                    )),
                );
            overlay = overlay.child(header);
            if self.lsp.call_hierarchy_loading {
                overlay = overlay.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(palette.muted)
                        .child("Loading call hierarchy…"),
                );
            } else if self.lsp.call_hierarchy_calls.is_empty() {
                overlay = overlay.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(palette.muted)
                        .child(match self.lsp.call_hierarchy_direction {
                            CallHierarchyDirection::Incoming => "No incoming calls.",
                            CallHierarchyDirection::Outgoing => "No outgoing calls.",
                        }),
                );
            } else {
                let rows = self
                    .lsp
                    .call_hierarchy_calls
                    .iter()
                    .enumerate()
                    .take(100)
                    .map(|(index, call)| {
                        let line = call.item.selection_range.start.line.saturating_add(1);
                        let file = call
                            .item
                            .uri
                            .rsplit('/')
                            .next()
                            .unwrap_or(call.item.uri.as_str());
                        let detail = call.item.detail.as_deref().unwrap_or(file);
                        let label = format!("{} · {detail}:{line}", call.item.name);
                        let uri = call.item.uri.clone();
                        let position = call.item.selection_range.start;
                        ListItem::new(("editor-call-hierarchy-item", index), palette)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.lsp.call_hierarchy_open = false;
                                if this.lsp.uri.as_deref() == Some(uri.as_str()) {
                                    this.goto_lsp_position(position, cx);
                                } else if let Some(navigate) =
                                    this.lsp.call_hierarchy_navigator.clone()
                                {
                                    navigate(uri.clone(), position, window, cx);
                                }
                                cx.notify();
                            }))
                            .child(SharedString::from(label))
                    });
                overlay = overlay.child(
                    div()
                        .id("editor-call-hierarchy-results")
                        .max_h(px(240.0))
                        .overflow_y_scroll()
                        .children(rows),
                );
            }
        }
        if let Some(actions) = self.lsp.code_actions.clone() {
            if !actions.is_empty() {
                shown = true;
                let rows = actions.iter().enumerate().take(10).map(|(index, action)| {
                    button(
                        ("editor-code-action-item", index),
                        palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .w_full()
                    .justify_start()
                    .child(SharedString::from(action.title.clone()))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.apply_code_action(index, cx);
                        },
                    ))
                });
                overlay = overlay
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(palette.muted)
                            .child("Code actions"),
                    )
                    .children(rows);
            }
        }
        if let Some(hover) = state.hover {
            if self.prefs.hover() && !hover.contents.is_empty() {
                shown = true;
                overlay = overlay.child(
                    div()
                        .p_2()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(hover.contents)),
                );
            }
        }
        shown.then(|| overlay.into_any_element())
    }

    pub(super) fn render_signature_help(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.lsp.state.snapshot();
        let current_position = self.current_lsp_position();
        let current_version = DocumentVersion::from_revision(self.editor_revision());
        if !signature_help_render_eligible(
            &state,
            &self.lsp.signature_help_state,
            self.lsp.signature_help_position,
            current_position,
            current_version,
            self.lsp.generation,
        ) {
            return None;
        }

        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let (char_width, line_height) = self.metrics;
        let bounds = self.bounds.map(|bounds| bounds.size);
        let width = bounds.map(|size| f32::from(size.width)).unwrap_or(640.0);
        let height = bounds.map(|size| f32::from(size.height)).unwrap_or(600.0);
        let popover_width = 360.0;
        let popover_height = 180.0;
        let cursor_left = self.gutter_width
            + self.doc.cursor.column.saturating_sub(self.scroll_left) as f32 * char_width;
        let left = cursor_left.clamp(8.0, (width - popover_width - 8.0).max(8.0));
        let cursor_top =
            (self.doc.cursor.line.saturating_sub(self.scroll_top) + 1) as f32 * line_height + 8.0;
        let top = if cursor_top + popover_height > height {
            (cursor_top - line_height - popover_height - 8.0).max(8.0)
        } else {
            cursor_top
        };

        let mut popover = div()
            .absolute()
            .top(px(top))
            .left(px(left))
            .id("editor-signature-help")
            .w(px(popover_width))
            .max_h(px(popover_height))
            .overflow_y_scroll()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow())
            .child(labonair_ui_kit::list_header(
                "Signature help",
                palette.muted,
            ));
        match (&self.lsp.signature_help_state, state.signature_help) {
            (SignatureHelpUiState::Loading, _) => {
                popover = popover.child(signature_help_message(palette, "Loading…"));
            }
            (SignatureHelpUiState::Empty, _) => {
                popover = popover.child(signature_help_message(
                    palette,
                    "No signature help is available at this position.",
                ));
            }
            (SignatureHelpUiState::Unavailable(message), _) => {
                popover = popover.child(signature_help_message(
                    palette,
                    format!("Unavailable: {message}"),
                ));
            }
            (SignatureHelpUiState::Error(message), _) => {
                popover =
                    popover.child(signature_help_message(palette, format!("Error: {message}")));
            }
            (SignatureHelpUiState::Ready, Some(help)) => {
                popover = popover.child(
                    div()
                        .px_2()
                        .pb_1()
                        .whitespace_normal()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(palette.fg)
                        .child(SharedString::from(help.label)),
                );
                if let Some(documentation) = help.documentation.filter(|text| !text.is_empty()) {
                    popover = popover.child(
                        div()
                            .px_2()
                            .pb_2()
                            .whitespace_normal()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(palette.muted)
                            .child(SharedString::from(documentation)),
                    );
                }
            }
            (SignatureHelpUiState::Ready, None) => {
                popover = popover.child(signature_help_message(
                    palette,
                    "No signature help is available at this position.",
                ));
            }
            (SignatureHelpUiState::Hidden, _) => return None,
        }
        Some(popover.into_any_element())
    }

    pub(super) fn render_rename_dialog(
        &self,
        input: &Entity<InputState>,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input_for_submit = input.clone();
        let field_state = if input.read(cx).focus_handle(cx).is_focused(window) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        div()
            .absolute()
            .top(px(12.0))
            .right(px(92.0))
            .w(px(360.0))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow())
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.muted)
                    .child("Rename symbol"),
            )
            .child(text_field_surface(
                "editor-rename-input",
                palette,
                field_state,
                text_input(input, palette),
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .mt_1()
                    .child(
                        button(
                            "editor-rename-cancel",
                            palette,
                            ButtonVariant::Subtle,
                            ButtonSize::Xs,
                        )
                        .child("Cancel")
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _window, cx| {
                                this.cancel_rename(cx);
                            },
                        )),
                    )
                    .child(
                        button(
                            "editor-rename-submit",
                            palette,
                            ButtonVariant::Filled,
                            ButtonSize::Xs,
                        )
                        .child("Rename")
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _window, cx| {
                                let value = input_for_submit.read(cx).value().to_string();
                                this.submit_rename(value, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_workspace_symbol_dialog(
        &self,
        input: &Entity<InputState>,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input_for_submit = input.clone();
        let field_state = if input.read(cx).focus_handle(cx).is_focused(window) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        div()
            .absolute()
            .top(px(12.0))
            .right(px(92.0))
            .w(px(360.0))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow())
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.muted)
                    .child("Go to workspace symbol"),
            )
            .child(text_field_surface(
                "editor-workspace-symbol-input",
                palette,
                field_state,
                text_input(input, palette),
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .mt_1()
                    .child(
                        button(
                            "editor-workspace-symbol-cancel",
                            palette,
                            ButtonVariant::Subtle,
                            ButtonSize::Xs,
                        )
                        .child("Cancel")
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _window, cx| {
                                this.cancel_workspace_symbol_query(cx);
                            },
                        )),
                    )
                    .child(
                        button(
                            "editor-workspace-symbol-submit",
                            palette,
                            ButtonVariant::Filled,
                            ButtonSize::Xs,
                        )
                        .child("Search")
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _window, cx| {
                                let query = input_for_submit.read(cx).value().to_string();
                                this.submit_workspace_symbol_query(&query, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}
