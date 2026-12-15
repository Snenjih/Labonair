// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings application and display-coordinate layout.

use super::*;

pub(super) struct DisplayLayoutCache {
    pub(super) revision: Revision,
    pub(super) config: DisplayConfig,
    pub(super) folds: Vec<FoldRange>,
    pub(super) inlay_hints: Vec<InlayHint>,
    pub(super) layout: DisplaySnapshot,
}

pub(super) struct SymbolCache {
    pub(super) revision: Revision,
    pub(super) language: Language,
    pub(super) symbols: Arc<[labonair_editor::DocumentSymbol]>,
    pub(super) folding_ranges: Arc<[FoldRange]>,
}

impl EditorView {
    /// Re-read the live preferences and reconcile the Vim layer without
    /// touching the document buffer.
    pub(super) fn apply_prefs(&mut self, cx: &mut Context<Self>) {
        let p = current_prefs(cx);
        if p == self.prefs {
            return;
        }
        if p.font().size != self.prefs.font().size {
            self.font_size_override = None;
            self.font_zoom_remainder = 0.0;
        }
        let inlay_hints_were_enabled = self.inlay_hints_enabled();
        let inlay_hints_setting_changed = p.inlay_hints() != self.prefs.inlay_hints();
        let code_lens_setting_changed = p.code_lens() != self.prefs.code_lens();
        let document_color_mode_changed =
            p.lsp_document_colors() != self.prefs.lsp_document_colors();
        let modal_mode_setting_changed =
            p.vim_mode() != self.prefs.vim_mode() || p.helix_mode() != self.prefs.helix_mode();
        let error_lens_was_enabled =
            self.inline_diagnostics_enabled() && self.diagnostics_enabled();
        let error_lens_delay_changed = p.error_lens_delay_ms() != self.prefs.error_lens_delay_ms();
        let git_blame_was_enabled = self.git_blame_enabled();
        let git_blame_setting_changed = p.git_blame_status() != self.prefs.git_blame_status();
        if git_blame_setting_changed {
            self.git.blame_enabled_override = None;
        }
        if p.diagnostics() != self.prefs.diagnostics() {
            self.diagnostics_enabled_override = None;
        }
        if p.error_lens() != self.prefs.error_lens() {
            self.inline_diagnostics_enabled_override = None;
        }
        if p.line_numbers() != self.prefs.line_numbers() {
            self.line_numbers_enabled_override = None;
        }
        if p.minimap_visibility() != self.prefs.minimap_visibility() {
            self.minimap_enabled_override = None;
        }
        if p.semantic_tokens() != self.prefs.semantic_tokens() {
            self.semantic_tokens_enabled_override = None;
        }
        if p.selections_menu() != self.prefs.selections_menu() {
            self.selections_menu_enabled_override = None;
        }
        if code_lens_setting_changed {
            self.code_lens_enabled_override = None;
        }
        if modal_mode_setting_changed {
            self.modal_mode_override = None;
        }
        self.prefs = p;
        let git_blame_is_enabled = self.git_blame_enabled();
        if git_blame_was_enabled != git_blame_is_enabled {
            if git_blame_is_enabled {
                self.schedule_git_blame(cx);
            } else {
                self.git.blame_generation = self.git.blame_generation.wrapping_add(1);
                self.git.blame_task = None;
                self.git.blame_request = None;
                self.git.blame = None;
            }
        }
        if inlay_hints_setting_changed {
            self.inlay_hints_enabled_override = None;
        }
        if !self.prefs.toolbar_quick_actions() && self.find.buffer_search_open {
            self.find.buffer_search_open = false;
            self.search_close(cx);
        }
        if !self.prefs.toolbar_quick_actions() {
            self.editor_controls_anchor = None;
        }
        if !self.selections_menu_enabled() {
            self.selection_menu_anchor = None;
        }
        if !self.inline_diagnostics_enabled() || !self.diagnostics_enabled() {
            self.error_lens_task = None;
            self.error_lens_revision = None;
        } else if !error_lens_was_enabled || error_lens_delay_changed {
            self.schedule_error_lens(cx);
        }
        self.cursor_blink_on = true;
        self.lsp.runtime.set_presentation_policy(
            self.prefs.diagnostics(),
            self.prefs.completion(),
            self.prefs.hover(),
            self.prefs.semantic_tokens(),
        );
        match self.active_modal_mode() {
            EditorModalMode::Normal => {
                self.vim = None;
                self.helix = None;
            }
            EditorModalMode::Vim => {
                self.helix = None;
                match &mut self.vim {
                    Some(vim) => vim.options = vim_options(&self.prefs),
                    None => self.vim = Some(Vim::new(vim_options(&self.prefs))),
                }
            }
            EditorModalMode::Helix => {
                self.vim = None;
                self.helix.get_or_insert_with(Helix::new);
            }
        }
        let inlay_hints_are_enabled = self.inlay_hints_enabled();
        if inlay_hints_were_enabled != inlay_hints_are_enabled {
            if inlay_hints_are_enabled {
                self.schedule_inlay_hints(0, cx);
            } else {
                self.lsp.inlay_hints_request = None;
                self.lsp.inlay_hints_request_serial = None;
                self.lsp.inlay_hints_request_range = None;
                self.lsp.state.clear_inlay_hints();
            }
        }
        if code_lens_setting_changed {
            if self.code_lens_enabled()
                && self.lsp.snapshot.capabilities.code_lens
                && self.lsp.snapshot.capabilities.execute_command
            {
                self.request_code_lenses(cx);
            } else {
                self.lsp.code_lenses.clear();
                self.lsp.code_lens_request_serial = None;
            }
        }
        if document_color_mode_changed {
            if self.prefs.lsp_document_colors() == EditorDocumentColorMode::Off {
                self.lsp.state.clear_document_colors();
            } else if self.lsp.snapshot.capabilities.document_colors {
                self.request_language_service(LanguageServiceRequest::DocumentColors, cx);
            }
        }
        self.lsp.snapshot = self.lsp.runtime.snapshot(
            self.doc.language,
            DocumentVersion::from_revision(self.editor_revision()),
            self.lsp.generation,
        );
        self.sync_language_server_activity(cx);
        self.schedule_autosave(cx);
        cx.notify();
    }

    pub(super) fn breadcrumbs_visible(&self) -> bool {
        self.breadcrumb_visible_override
            .unwrap_or_else(|| self.prefs.toolbar_breadcrumbs())
    }

    pub(super) fn diagnostics_enabled(&self) -> bool {
        self.diagnostics_enabled_override
            .unwrap_or_else(|| self.prefs.diagnostics())
    }

    pub(super) fn inline_diagnostics_enabled(&self) -> bool {
        self.inline_diagnostics_enabled_override
            .unwrap_or_else(|| self.prefs.error_lens())
    }

    pub(super) fn line_numbers_enabled(&self) -> bool {
        self.line_numbers_enabled_override.unwrap_or_else(|| {
            self.vim
                .as_ref()
                .map(|vim| vim.options.number)
                .unwrap_or_else(|| self.prefs.line_numbers())
        })
    }

    pub(super) fn minimap_visibility(&self) -> EditorMinimapVisibility {
        self.minimap_enabled_override
            .map(|enabled| {
                if enabled {
                    EditorMinimapVisibility::Always
                } else {
                    EditorMinimapVisibility::Never
                }
            })
            .unwrap_or_else(|| self.prefs.minimap_visibility())
    }

    pub(super) fn minimap_enabled(&self) -> bool {
        self.minimap_enabled_override
            .unwrap_or_else(|| self.prefs.minimap())
    }

    pub(super) fn semantic_tokens_enabled(&self) -> bool {
        self.semantic_tokens_enabled_override
            .unwrap_or_else(|| self.prefs.semantic_tokens())
    }

    pub(super) fn selections_menu_enabled(&self) -> bool {
        self.selections_menu_enabled_override
            .unwrap_or_else(|| self.prefs.selections_menu())
    }

    pub(super) fn git_blame_enabled(&self) -> bool {
        self.git
            .blame_enabled_override
            .unwrap_or_else(|| self.prefs.git_blame_status())
    }

    pub(super) fn editor_control_enabled(&self, control: EditorControl) -> bool {
        match control {
            EditorControl::Diagnostics => self.diagnostics_enabled(),
            EditorControl::InlineDiagnostics => self.inline_diagnostics_enabled(),
            EditorControl::GitBlame => self.git_blame_enabled(),
            EditorControl::LineNumbers => self.line_numbers_enabled(),
            EditorControl::Minimap => self.minimap_enabled(),
            EditorControl::SelectionMenu => self.selections_menu_enabled(),
            EditorControl::InlayHints => self.inlay_hints_enabled(),
            EditorControl::CodeLens => self.code_lens_enabled(),
            EditorControl::SemanticHighlights => self.semantic_tokens_enabled(),
            EditorControl::VimMode => self.vim.is_some(),
            EditorControl::HelixMode => self.helix.is_some(),
        }
    }

    pub(super) fn active_modal_mode(&self) -> EditorModalMode {
        self.modal_mode_override.unwrap_or_else(|| {
            if self.prefs.vim_mode() {
                EditorModalMode::Vim
            } else if self.prefs.helix_mode() {
                EditorModalMode::Helix
            } else {
                EditorModalMode::Normal
            }
        })
    }

    pub(super) fn toggle_editor_control(&mut self, control: EditorControl, cx: &mut Context<Self>) {
        match control {
            EditorControl::Diagnostics => {
                let enabled = !self.diagnostics_enabled();
                self.diagnostics_enabled_override = Some(enabled);
                if !enabled {
                    self.error_lens_task = None;
                    self.error_lens_revision = None;
                } else if self.inline_diagnostics_enabled() {
                    self.schedule_error_lens(cx);
                }
            }
            EditorControl::InlineDiagnostics => {
                let enabled = !self.inline_diagnostics_enabled();
                self.inline_diagnostics_enabled_override = Some(enabled);
                if !enabled || !self.diagnostics_enabled() {
                    self.error_lens_task = None;
                    self.error_lens_revision = None;
                } else {
                    self.schedule_error_lens(cx);
                }
            }
            EditorControl::GitBlame => {
                let enabled = !self.git_blame_enabled();
                self.git.blame_enabled_override = Some(enabled);
                if enabled {
                    self.schedule_git_blame(cx);
                } else {
                    self.git.blame_generation = self.git.blame_generation.wrapping_add(1);
                    self.git.blame_task = None;
                    self.git.blame_request = None;
                    self.git.blame = None;
                }
            }
            EditorControl::LineNumbers => {
                self.line_numbers_enabled_override = Some(!self.line_numbers_enabled());
            }
            EditorControl::Minimap => {
                self.minimap_enabled_override = Some(!self.minimap_enabled());
            }
            EditorControl::SelectionMenu => {
                let enabled = !self.selections_menu_enabled();
                self.selections_menu_enabled_override = Some(enabled);
                if !enabled {
                    self.selection_menu_anchor = None;
                }
            }
            EditorControl::InlayHints => self.toggle_inlay_hints(cx),
            EditorControl::CodeLens => {
                let enabled = !self.code_lens_enabled();
                self.code_lens_enabled_override = Some(enabled);
                if enabled
                    && self.lsp.snapshot.capabilities.code_lens
                    && self.lsp.snapshot.capabilities.execute_command
                {
                    self.request_code_lenses(cx);
                } else {
                    self.lsp.code_lenses.clear();
                    self.lsp.code_lens_request_serial = None;
                }
            }
            EditorControl::SemanticHighlights => {
                self.semantic_tokens_enabled_override = Some(!self.semantic_tokens_enabled());
            }
            EditorControl::VimMode => {
                self.set_modal_mode(if self.active_modal_mode() == EditorModalMode::Vim {
                    EditorModalMode::Normal
                } else {
                    EditorModalMode::Vim
                });
            }
            EditorControl::HelixMode => {
                self.set_modal_mode(if self.active_modal_mode() == EditorModalMode::Helix {
                    EditorModalMode::Normal
                } else {
                    EditorModalMode::Helix
                });
            }
        }
        cx.notify();
    }

    pub(super) fn set_modal_mode(&mut self, mode: EditorModalMode) {
        self.modal_mode_override = Some(mode);
        self.vim = (mode == EditorModalMode::Vim).then(|| Vim::new(vim_options(&self.prefs)));
        self.helix = (mode == EditorModalMode::Helix).then(Helix::new);
    }

    pub(super) fn file_limit_bytes(&self) -> u64 {
        u64::from(self.prefs.max_file_size_mb()) * 1024 * 1024
    }

    /// The size the buffer renders at: this editor's session zoom, else the
    /// resolved editor size from typography (ADR 0010).
    pub(super) fn effective_font_size(&self, cx: &App) -> u32 {
        self.font_size_override
            .unwrap_or_else(|| self.theme.read(cx).font_size(FontRole::Editor).round() as u32)
            .clamp(6, 96)
    }

    pub(super) fn adjust_font_size(&mut self, steps: i32, cx: &mut Context<Self>) {
        if steps == 0 {
            return;
        }
        let current = self.effective_font_size(cx) as i32;
        let next = (current + steps).clamp(6, 96) as u32;
        if next != current as u32 {
            self.font_size_override = Some(next);
            cx.notify();
        }
    }

    /// One indentation step for a Tab press outside Vim mode.
    pub(super) fn indent_unit(&self) -> String {
        if self.prefs.indent_with_tabs() {
            "\t".to_string()
        } else {
            " ".repeat((self.prefs.tab_size().max(1)) as usize)
        }
    }

    /// Soft-wrap width in columns (0 = wrapping off), from the
    /// `editor_word_wrap` preference and the measured content width.
    /// Mirrors CodeMirror's `EditorView.lineWrapping`.
    pub(super) fn wrap_cols(&self) -> usize {
        if !self.prefs.word_wrap() {
            return 0;
        }
        let (cw, _) = self.metrics;
        let width = self.bounds.map(|b| f32::from(b.size.width)).unwrap_or(0.0) - self.gutter_width;
        if cw <= 0.0 || width <= cw * 2.0 {
            return 0;
        }
        (width / cw).floor() as usize
    }

    pub(super) fn content_width_columns(&self) -> usize {
        let (cw, _) = self.metrics;
        let width = self
            .bounds
            .map(|bounds| f32::from(bounds.size.width))
            .unwrap_or(640.0)
            - self.gutter_width;
        if cw <= 0.0 || width <= 0.0 {
            1
        } else {
            (width / cw).floor() as usize
        }
    }

    pub(super) fn display_config(&self) -> DisplayConfig {
        let whitespace = match self.prefs.whitespace() {
            "all" => WhitespaceMode::All,
            "selection" => WhitespaceMode::Selection,
            "boundary" => WhitespaceMode::Boundary,
            _ => WhitespaceMode::None,
        };
        DisplayConfig {
            wrap_columns: (self.wrap_cols() > 0).then_some(self.wrap_cols()),
            show_line_numbers: self.line_numbers_enabled(),
            relative_line_numbers: self
                .vim
                .as_ref()
                .map(|vim| vim.options.relativenumber)
                .unwrap_or_else(|| self.prefs.relative_line_numbers()),
            indentation_guides: self.prefs.indentation_guides(),
            whitespace,
            whitespace_space_marker: self.prefs.whitespace_space_marker(),
            whitespace_tab_marker: self.prefs.whitespace_tab_marker(),
            scroll_beyond_last_line: self.prefs.scroll_beyond_last_line(),
        }
    }

    pub(super) fn display_layout(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
        config: DisplayConfig,
    ) -> &DisplaySnapshot {
        let service_state = self.lsp.state.snapshot();
        let mut inlay_hints = if self.inlay_hints_enabled() {
            service_state
                .inlay_hints
                .into_iter()
                .filter(|hint| self.inlay_hint_kind_visible(hint.kind))
                .collect()
        } else {
            Vec::new()
        };
        if self.prefs.lsp_document_colors() == EditorDocumentColorMode::Inlay
            && service_state.version == DocumentVersion::from_revision(snapshot.revision())
        {
            inlay_hints.extend(
                service_state
                    .document_colors
                    .into_iter()
                    .map(|color| InlayHint {
                        position: color.range.end,
                        label: " ".into(),
                        kind: InlayHintKind::Other,
                        tooltip: None,
                        padding_left: false,
                        padding_right: false,
                    }),
            );
        }
        let needs_rebuild = self.display_layout_cache.as_ref().is_none_or(|cache| {
            cache.revision != snapshot.revision()
                || cache.config != config
                || cache.folds != self.folds
                || cache.inlay_hints != inlay_hints
        });
        let cached = self.display_layout_cache.take().filter(|_| !needs_rebuild);
        let cache = if let Some(cache) = cached {
            cache
        } else {
            // The visual row can move when edits, folds, hints, or wrapping
            // change. Keep the logical line anchor and start at its first row.
            if self.scroll_visual_top.take().is_some() {
                self.scroll_offset_y = 0.0;
            }
            let hinted_columns = inlay_hints
                .iter()
                .map(|hint| {
                    hint.label.chars().count()
                        + usize::from(hint.padding_left)
                        + usize::from(hint.padding_right)
                })
                .sum::<usize>();
            let layout_height = snapshot
                .byte_len()
                .saturating_add(hinted_columns)
                .saturating_add(snapshot.line_count())
                .saturating_add(1);
            let layout = DisplayMap::build_with_inlay_hints(
                snapshot,
                Viewport {
                    height_rows: layout_height,
                    ..Default::default()
                },
                config,
                &self.folds,
                &inlay_hints,
            );
            DisplayLayoutCache {
                revision: snapshot.revision(),
                config,
                folds: self.folds.clone(),
                inlay_hints,
                layout,
            }
        };
        &self.display_layout_cache.insert(cache).layout
    }

    pub(super) fn inlay_hint_kind_visible(&self, kind: InlayHintKind) -> bool {
        match kind {
            InlayHintKind::Type => self.prefs.inlay_type_hints(),
            InlayHintKind::Parameter => self.prefs.inlay_parameter_hints(),
            InlayHintKind::Other => self.prefs.inlay_other_hints(),
        }
    }

    /// Build the visible editor-owned display snapshot from the cached
    /// document-wide coordinate layout. Only the visible rows are cloned for
    /// this paint pass.
    pub(super) fn display_snapshot(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> labonair_editor::DisplaySnapshot {
        let config = self.display_config();
        let visible_rows = self.visible_rows().saturating_add(2);
        let width_columns = self.wrap_cols().max(self.content_width_columns()).max(1);
        self.display_layout(snapshot, config);
        let scroll_left = self.scroll_left;
        let scroll_top = self.scroll_top;
        let scroll_visual_top = self.scroll_visual_top;
        let layout = self.display_layout(snapshot, config);
        let top_row =
            scroll_visual_top.unwrap_or_else(|| layout.logical_line_to_visual_row(scroll_top));
        layout.for_viewport(Viewport {
            top_row,
            left_column: scroll_left,
            height_rows: visible_rows,
            width_columns,
        })
    }

    /// Vertical caret motion across visual (wrapped) rows. Returns `false` when
    /// soft-wrap is off so the caller falls back to logical [`Motion`].
    pub(super) fn wrap_vertical(
        &mut self,
        down: bool,
        extend: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.wrap_cols() == 0 {
            return false;
        }
        let cur = self.doc.cursor;
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        let layout = self.display_layout(&snapshot, config);
        let Some((visual_row, display_column)) = layout.position_to_display(cur) else {
            return false;
        };
        let target_row = if down {
            visual_row.saturating_add(1)
        } else {
            let Some(previous) = visual_row.checked_sub(1) else {
                return true;
            };
            previous
        };
        let Some(target) = layout.display_to_position(target_row, display_column) else {
            return true;
        };
        self.doc.set_caret(target, extend);
        self.ensure_cursor_visible(cx);
        cx.notify();
        true
    }

    /// Home / End across the current visual row. Returns `false` when soft-wrap
    /// is off.
    pub(super) fn wrap_horizontal(
        &mut self,
        end: bool,
        extend: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.wrap_cols() == 0 {
            return false;
        }
        let cur = self.doc.cursor;
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        let layout = self.display_layout(&snapshot, config);
        let Some((visual_row, _)) = layout.position_to_display(cur) else {
            return false;
        };
        let target_column = if end { layout.max_line_width } else { 0 };
        let Some(target) = layout.display_to_position(visual_row, target_column) else {
            return false;
        };
        self.doc.set_caret(target, extend);
        self.ensure_cursor_visible(cx);
        cx.notify();
        true
    }

    /// Point the highlighter at the current document's language and force a
    /// re-parse (called after a load / reload).
    pub(super) fn resync_syntax(&mut self) {
        self.syntax.set_language(self.doc.language);
        self.syntax.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn soft_wrap_navigation_crosses_visual_rows(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.metrics = (8.0, 18.0);
                v.gutter_width = 48.0;
                v.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(408.0),
                        height: px(360.0),
                    },
                });
                v.prefs = editor_prefs(|e| e.editor_word_wrap = Some(true));
                assert_eq!(v.wrap_cols(), 45);

                let long: String = "x".repeat(120);
                v.doc = Document::from_file("t.txt".into(), &long, 1);
                v.doc.set_caret(Position::new(0, 10), false);

                assert!(v.wrap_vertical(true, false, cx));
                assert_eq!(v.doc.cursor.column, 55, "down one visual row = +cols");
                assert!(v.wrap_vertical(true, false, cx));
                assert_eq!(v.doc.cursor.column, 100);
                assert!(v.wrap_vertical(false, false, cx));
                assert_eq!(v.doc.cursor.column, 55, "up one visual row = -cols");

                assert!(v.wrap_horizontal(false, false, cx));
                assert_eq!(v.doc.cursor.column, 45, "home = start of visual row");
                assert!(v.wrap_horizontal(true, false, cx));
                assert_eq!(v.doc.cursor.column, 90, "end = end of visual row");
            });
        });
    }

    #[gpui::test]
    fn soft_wrap_disabled_falls_back_to_logical(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.prefs = editor_prefs(|e| e.editor_word_wrap = Some(false));
                assert_eq!(v.wrap_cols(), 0);
                assert!(!v.wrap_vertical(true, false, cx));
                assert!(!v.wrap_horizontal(true, false, cx));
            });
        });
    }
}
