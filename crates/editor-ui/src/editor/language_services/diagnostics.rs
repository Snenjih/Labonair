// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Project diagnostics list and diagnostic stepping of one editor.

use super::super::*;

impl EditorView {
    pub(in crate::editor) fn show_diagnostics(&mut self, cx: &mut Context<Self>) {
        let diagnostics = self
            .lsp
            .diagnostic_registry
            .snapshot()
            .into_iter()
            .map(|row| {
                let severity = row.diagnostic.severity;
                let severity_name = match severity {
                    labonair_editor::DiagnosticSeverity::Error => "Error",
                    labonair_editor::DiagnosticSeverity::Warning => "Warning",
                    labonair_editor::DiagnosticSeverity::Information => "Information",
                    labonair_editor::DiagnosticSeverity::Hint => "Hint",
                };
                ProjectDiagnosticResult {
                    severity,
                    target: NavigationTarget {
                        name: format!("{severity_name}: {}", row.diagnostic.message),
                        uri: Some(row.uri),
                        range: row.diagnostic.range,
                        selection_range: row.diagnostic.range,
                    },
                }
            })
            .collect::<Vec<_>>();
        if diagnostics.is_empty() {
            notify_info(
                cx,
                "Project Diagnostics",
                "No problems in open editor buffers.",
            );
            return;
        }
        self.lsp.project_diagnostics = Some(diagnostics);
        self.lsp.project_diagnostics_show_warnings = true;
        self.lsp.navigation_results_title = "Project Diagnostics".into();
        self.lsp.navigation_result_direct = false;
        self.lsp.navigation_results_selected = 0;
        self.refresh_visible_project_diagnostics();
        cx.notify();
    }

    pub(in crate::editor) fn refresh_visible_project_diagnostics(&mut self) {
        let Some(diagnostics) = self.lsp.project_diagnostics.as_ref() else {
            return;
        };
        let targets = diagnostics
            .iter()
            .filter(|result| {
                self.lsp.project_diagnostics_show_warnings
                    || result.severity != labonair_editor::DiagnosticSeverity::Warning
            })
            .map(|result| result.target.clone())
            .collect::<Vec<_>>();
        self.lsp.navigation_results_selected = self
            .lsp
            .navigation_results_selected
            .min(targets.len().saturating_sub(1));
        self.lsp.navigation_results = Some(targets);
    }

    pub(in crate::editor) fn toggle_project_diagnostic_warnings(&mut self, cx: &mut Context<Self>) {
        if self.lsp.project_diagnostics.is_none() {
            return;
        }
        self.lsp.project_diagnostics_show_warnings = !self.lsp.project_diagnostics_show_warnings;
        self.lsp.navigation_results_selected = 0;
        self.refresh_visible_project_diagnostics();
        cx.notify();
    }

    pub(in crate::editor) fn request_project_diagnostic_refresh(&mut self, cx: &mut Context<Self>) {
        if self.lsp.project_diagnostics.is_some() {
            cx.emit(EditorEvent::ProjectDiagnosticsRefreshRequested);
        }
    }

    /// Re-run the diagnostic request for this open document. Pull-capable
    /// language servers fetch a fresh result; push-only servers continue to
    /// update the shared registry from their normal publish notifications.
    pub fn refresh_project_diagnostics(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.lsp.open || self.lsp.uri.is_none() {
            return false;
        }
        self.request_language_service(LanguageServiceRequest::Diagnostics, cx);
        true
    }

    pub(in crate::editor) fn navigate_diagnostic(&mut self, forward: bool, cx: &mut Context<Self>) {
        let diagnostics = self
            .lsp
            .state
            .snapshot()
            .diagnostics
            .into_iter()
            .filter(|diagnostic| {
                scrollbar_shows_diagnostic(
                    diagnostic.severity,
                    self.prefs.diagnostics_max_severity(),
                )
            })
            .collect::<Vec<_>>();
        if diagnostics.is_empty() {
            notify_info(
                cx,
                "Editor diagnostics",
                "No diagnostics for the current document.",
            );
            return;
        }
        if forward {
            self.lsp.diagnostic_index = (self.lsp.diagnostic_index + 1) % diagnostics.len();
        } else if self.lsp.diagnostic_index == 0 {
            self.lsp.diagnostic_index = diagnostics.len() - 1;
        } else {
            self.lsp.diagnostic_index -= 1;
        }
        let position = diagnostics[self.lsp.diagnostic_index]
            .range
            .start
            .to_position(&self.doc.snapshot());
        self.doc.set_caret(position, false);
        self.ensure_cursor_visible(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn show_diagnostics_lists_rows_from_open_project_buffers(cx: &mut TestAppContext) {
        use labonair_editor::language_services::DiagnosticSeverity;

        let diagnostics = ProjectDiagnosticRegistry::default();
        let diagnostic = |line, severity, message: &str| labonair_editor::Diagnostic {
            range: LspRange {
                start: LspPosition { line, character: 0 },
                end: LspPosition { line, character: 1 },
            },
            severity,
            message: message.into(),
            source: labonair_editor::LanguageServerId::new("test-lsp"),
            code: None,
        };
        diagnostics.update_document(
            PathBuf::from("/workspace/a.rs"),
            "file:///workspace/a.rs".into(),
            vec![diagnostic(2, DiagnosticSeverity::Error, "missing type")],
        );
        diagnostics.update_document(
            PathBuf::from("/workspace/b.rs"),
            "file:///workspace/b.rs".into(),
            vec![diagnostic(7, DiagnosticSeverity::Warning, "unused value")],
        );

        let view = cx.update(|cx| {
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
            cx.new(|cx| {
                EditorView::new_with_project_diagnostics(
                    theme,
                    Arc::new(LanguageServiceRuntime::default()),
                    diagnostics,
                    cx,
                )
            })
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("/workspace/current.rs".into(), "fn main() {}", 1);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::SHOW_DIAGNOSTICS,
                    cx
                ));

                let rows = this
                    .lsp
                    .navigation_results
                    .as_ref()
                    .expect("diagnostics list");
                assert_eq!(this.lsp.navigation_results_title, "Project Diagnostics");
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].name, "Error: missing type");
                assert_eq!(rows[0].uri.as_deref(), Some("file:///workspace/a.rs"));
                assert_eq!(rows[0].selection_range.start.line, 2);
                assert_eq!(rows[1].name, "Warning: unused value");
                assert_eq!(rows[1].uri.as_deref(), Some("file:///workspace/b.rs"));
                assert_eq!(rows[1].selection_range.start.line, 7);

                this.toggle_project_diagnostic_warnings(cx);
                let without_warnings = this.lsp.navigation_results.as_ref().expect("filtered rows");
                assert_eq!(without_warnings.len(), 1);
                assert_eq!(without_warnings[0].name, "Error: missing type");
                assert!(!this.lsp.project_diagnostics_show_warnings);

                this.toggle_project_diagnostic_warnings(cx);
                assert_eq!(this.lsp.navigation_results.as_ref().map(Vec::len), Some(2));
                assert!(this.lsp.project_diagnostics_show_warnings);
            });
        });
    }

    #[gpui::test]
    fn diagnostic_messages_appear_when_hovering_the_source_range(cx: &mut TestAppContext) {
        use labonair_editor::language_services::DiagnosticSeverity;

        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "abc", 1);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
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
                    response: Ok(LanguageServiceResponse::Diagnostics(vec![
                        labonair_editor::Diagnostic {
                            range: LspRange {
                                start: LspPosition {
                                    line: 0,
                                    character: 1,
                                },
                                end: LspPosition {
                                    line: 0,
                                    character: 2,
                                },
                            },
                            severity: DiagnosticSeverity::Warning,
                            message: "suspicious value".into(),
                            source: labonair_editor::LanguageServerId::new("test-lsp"),
                            code: Some("W17".into()),
                        },
                    ])),
                }));

                this.update_hover(gpui::point(px(5.0), px(0.0)), cx);
                assert_eq!(
                    this.hover.as_ref().map(|(_, text)| text.as_ref()),
                    Some("Warning (W17): suspicious value\ntest-lsp")
                );
            });
        });
    }
}
