// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hover, inlay hints, code lenses, document links and error lens of one editor.

use super::super::*;

impl EditorView {
    pub(in crate::editor) fn schedule_inlay_hints(
        &mut self,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.inlay_hints_enabled()
            || !self.lsp.open
            || !self.lsp.snapshot.capabilities.inlay_hints
        {
            return;
        }
        self.lsp.inlay_hints_request_serial = None;
        self.lsp.inlay_hints_request_range = None;
        self.lsp.inlay_hints_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay_ms))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.inlay_hints_request = None;
                this.request_visible_inlay_hints(cx);
            });
        }));
    }

    pub(in crate::editor) fn request_visible_inlay_hints(&mut self, cx: &mut Context<Self>) {
        if !self.inlay_hints_enabled()
            || !self.lsp.open
            || !self.lsp.snapshot.capabilities.inlay_hints
        {
            return;
        }
        let range = self.visible_inlay_range();
        self.request_language_service(LanguageServiceRequest::InlayHints { range }, cx);
    }

    pub(in crate::editor) fn visible_inlay_range(&self) -> LspRange {
        let snapshot = self.doc.snapshot();
        let start_line = self.scroll_top.min(snapshot.line_count().saturating_sub(1));
        let end_line = start_line
            .saturating_add(self.visible_rows().max(1))
            .min(snapshot.line_count().saturating_sub(1));
        LspRange {
            start: LspPosition::from_position(&snapshot, Position::new(start_line, 0)),
            end: LspPosition::from_position(
                &snapshot,
                Position::new(end_line, snapshot.line_len(end_line)),
            ),
        }
    }

    /// Debounced hover requests keep pointer movement cheap while exposing
    /// the same typed LSP hover result used by the local process and syntax
    /// fallback providers.
    pub(in crate::editor) fn schedule_language_hover(
        &mut self,
        position: Position,
        cx: &mut Context<Self>,
    ) {
        if !self.prefs.hover() || self.lsp.hover_position == Some(position) {
            return;
        }
        self.lsp.hover_position = Some(position);
        self.lsp.hover_request = None;
        self.lsp.state.clear_hover();
        self.lsp.hover_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(450))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.lsp.hover_request = None;
                if this.lsp.hover_position != Some(position) {
                    return;
                }
                let snapshot = this.doc.snapshot();
                this.request_language_service(
                    LanguageServiceRequest::Hover {
                        position: LspPosition::from_position(&snapshot, position),
                    },
                    cx,
                );
            });
        }));
    }

    pub(in crate::editor) fn schedule_error_lens(&mut self, cx: &mut Context<Self>) {
        self.error_lens_task = None;
        self.error_lens_revision = None;
        if !self.inline_diagnostics_enabled() || !self.diagnostics_enabled() {
            cx.notify();
            return;
        }
        if self.lsp.state.snapshot().diagnostics.is_empty() {
            cx.notify();
            return;
        }

        let revision = self.editor_revision();
        let delay = std::time::Duration::from_millis(self.prefs.error_lens_delay_ms());
        self.error_lens_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update(cx, |this, cx| {
                if this.editor_revision() != revision
                    || !this.inline_diagnostics_enabled()
                    || !this.diagnostics_enabled()
                {
                    return;
                }
                this.error_lens_revision = Some(revision);
                this.error_lens_task = None;
                cx.notify();
            });
        }));
    }

    /// Recompute [`Self::hover`] for a mouse position over the text area.
    pub(in crate::editor) fn update_hover(
        &mut self,
        mouse_pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.doc.snapshot();
        let doc_pos = self.position_at(mouse_pos);
        let language_state = self.lsp.state.snapshot();
        let max_severity = self.prefs.diagnostics_max_severity();
        let diagnostic_hover = if self.diagnostics_enabled() {
            diagnostic_at_position(
                &language_state.diagnostics,
                &snapshot,
                doc_pos,
                |severity| scrollbar_shows_diagnostic(severity, max_severity),
            )
            .map(diagnostic_hover_text)
        } else {
            None
        };
        let inlay_hover = self
            .inlay_hints_enabled()
            .then(|| {
                inlay_hint_tooltip_at_position(
                    &language_state.inlay_hints,
                    &snapshot,
                    doc_pos,
                    |kind| self.inlay_hint_kind_visible(kind),
                )
                .map(str::to_string)
            })
            .flatten();
        let color_hover = (self.prefs.lsp_document_colors() != EditorDocumentColorMode::Off)
            .then(|| {
                document_color_at_position(&language_state.document_colors, &snapshot, doc_pos)
                    .map(document_color_hover_text)
            })
            .flatten();
        let document_link_hover = self.document_link_at_position(doc_pos).and_then(|link| {
            link.target.as_ref().map(|target| {
                let description = link
                    .tooltip
                    .clone()
                    .unwrap_or_else(|| format!("Open {target}"));
                format!("{description} · Ctrl/Cmd-click to open")
            })
        });
        let next = diagnostic_hover
            .map(|text| (mouse_pos, SharedString::from(text)))
            .or_else(|| inlay_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| color_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| document_link_hover.map(|text| (mouse_pos, SharedString::from(text))))
            .or_else(|| {
                if self.is_settings_json() {
                    let offset = snapshot.position_to_byte(doc_pos);
                    let text = snapshot.text();
                    labonair_settings_json::json_path_at_offset(&text, offset).and_then(|path| {
                        let refs: Vec<&str> = path.iter().map(String::as_str).collect();
                        labonair_settings::description_for_path(&refs)
                            .map(|desc| (mouse_pos, SharedString::from(desc)))
                    })
                } else {
                    None
                }
            });
        let changed = next.is_some() || self.hover.is_some();
        self.hover = next;
        if changed {
            cx.notify();
        }
    }

    pub(in crate::editor) fn inlay_hints_enabled(&self) -> bool {
        self.inlay_hints_enabled_override
            .unwrap_or_else(|| self.prefs.inlay_hints())
    }

    pub(in crate::editor) fn toggle_inlay_hints(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.inlay_hints_enabled();
        self.inlay_hints_enabled_override = Some(enabled);
        if enabled {
            self.schedule_inlay_hints(0, cx);
        } else {
            self.lsp.inlay_hints_request = None;
            self.lsp.inlay_hints_request_serial = None;
            self.lsp.inlay_hints_request_range = None;
            self.lsp.state.clear_inlay_hints();
            cx.notify();
        }
    }

    pub(in crate::editor) fn code_lens_enabled(&self) -> bool {
        self.code_lens_enabled_override
            .unwrap_or_else(|| self.prefs.code_lens())
    }

    pub(in crate::editor) fn request_code_lenses(&mut self, cx: &mut Context<Self>) {
        if !self.code_lens_enabled()
            || !self.lsp.snapshot.capabilities.code_lens
            || !self.lsp.snapshot.capabilities.execute_command
        {
            return;
        }
        self.request_language_service(LanguageServiceRequest::CodeLenses, cx);
    }

    pub(in crate::editor) fn request_document_links(&mut self, cx: &mut Context<Self>) {
        if !self.lsp.snapshot.capabilities.document_links {
            return;
        }
        self.request_language_service(LanguageServiceRequest::DocumentLinks, cx);
    }

    pub(in crate::editor) fn document_link_at_position(
        &self,
        position: Position,
    ) -> Option<&DocumentLink> {
        let snapshot = self.doc.snapshot();
        document_link_at_position(&self.lsp.document_links, &snapshot, position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;
    use labonair_editor::{DocumentColor, DocumentColorValue};

    #[gpui::test]
    fn toggle_inlay_hints_is_editor_owned_and_overrides_the_default_off_setting(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(!this.inlay_hints_enabled());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_INLAY_HINTS,
                    cx
                ));
                assert!(this.inlay_hints_enabled());
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::TOGGLE_INLAY_HINTS,
                    cx
                ));
                assert!(!this.inlay_hints_enabled());
                assert!(this.lsp.state.snapshot().inlay_hints.is_empty());
            });
        });
    }

    #[gpui::test]
    fn inlay_hint_results_are_discarded_after_viewport_changes(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "a\nb\nc", 1);
                this.lsp.inlay_hints_request_serial = Some(4);
                this.lsp.inlay_hints_request_range = Some(this.visible_inlay_range());
                let range = this.lsp.inlay_hints_request_range;
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::InlayHints,
                    4,
                    None,
                ));

                this.scroll_top = 1;
                assert_ne!(this.visible_inlay_range(), range.expect("requested range"));
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::InlayHints,
                    4,
                    None,
                ));
            });
        });
    }

    #[gpui::test]
    fn inlay_hints_project_as_virtual_text_and_respect_kind_settings(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.doc = Document::from_file("test.rs".into(), "let x=1;", 1);
                this.inlay_hints_enabled_override = Some(true);
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::InlayHints(vec![InlayHint {
                        position: LspPosition {
                            line: 0,
                            character: 5,
                        },
                        label: ": i32".into(),
                        kind: InlayHintKind::Type,
                        tooltip: None,
                        padding_left: true,
                        padding_right: false,
                    }])),
                }));

                let snapshot = this.doc.snapshot();
                let config = this.display_config();
                let layout = this.display_layout(&snapshot, config);
                assert_eq!(
                    layout.rows[0].text_projection(&snapshot).text,
                    "let x : i32=1;"
                );
                assert_eq!(this.doc.text(), "let x=1;");

                this.prefs =
                    editor_prefs(|settings| settings.editor_inlay_type_hints = Some(false));
                this.display_layout_cache = None;
                let config = this.display_config();
                let layout = this.display_layout(&snapshot, config);
                assert_eq!(layout.rows[0].text_projection(&snapshot).text, "let x=1;");
            });
        });
    }

    #[gpui::test]
    fn inlay_hint_tooltip_appears_over_virtual_text(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "abc", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.inlay_hints_enabled_override = Some(true);
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(100.0),
                        height: px(40.0),
                    },
                });
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test-lsp"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::InlayHints(vec![InlayHint {
                        position: LspPosition {
                            line: 0,
                            character: 1,
                        },
                        label: ": String".into(),
                        kind: InlayHintKind::Type,
                        tooltip: Some("The inferred type of this value".into()),
                        padding_left: true,
                        padding_right: false,
                    }])),
                }));

                this.update_hover(gpui::point(px(15.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("The inferred type of this value")
                );
            });
        });
    }

    #[gpui::test]
    fn document_color_hover_shows_the_server_color_value(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.css".into(), "color: #ff00aa;", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(200.0),
                        height: px(40.0),
                    },
                });
                let version = DocumentVersion::from_revision(this.editor_revision());
                let generation = this.lsp.generation;
                this.lsp.state.set_document_generation(version, generation);
                let color = DocumentColor {
                    range: LspRange {
                        start: LspPosition {
                            line: 0,
                            character: 7,
                        },
                        end: LspPosition {
                            line: 0,
                            character: 14,
                        },
                    },
                    color: DocumentColorValue {
                        red: 255,
                        green: 0,
                        blue: 170,
                        alpha: 255,
                    },
                };
                assert!(this.lsp.state.apply(LanguageServiceResult {
                    server: labonair_editor::LanguageServerId::new("test-lsp"),
                    version,
                    generation,
                    response: Ok(LanguageServiceResponse::DocumentColors(vec![color])),
                }));

                let snapshot = this.doc.snapshot();
                let display = this
                    .display_layout(&snapshot, this.display_config())
                    .clone();
                assert_eq!(
                    display.rows[0].text_projection(&snapshot).text,
                    "color: #ff00aa ;"
                );
                this.update_hover(gpui::point(px(80.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("#FF00AA")
                );
            });
        });
    }
}
