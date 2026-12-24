// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The per-paint data every row builder reads, computed once from the view.

use super::super::*;

/// Everything a paint pass derives from the view state before any element is
/// built. Row builders read this and never touch the theme or the document
/// directly.
pub(super) struct RenderFrame {
    pub(super) colors: EditorSurface,
    pub(super) bg: Hsla,
    pub(super) fg: Hsla,
    pub(super) muted: Hsla,
    pub(super) accent: Hsla,
    pub(super) selection_bg: Hsla,
    pub(super) gutter_bg: Hsla,
    pub(super) font: Font,
    pub(super) font_px: f32,
    pub(super) line_h: f32,
    pub(super) char_w: f32,
    pub(super) snapshot: BufferSnapshot,
    pub(super) display: DisplaySnapshot,
    pub(super) wrapping: bool,
    pub(super) first_visual: usize,
    pub(super) scroll_offset_y: f32,
    pub(super) content_w: f32,
    pub(super) gutter_width: f32,
    pub(super) git_decorations: Vec<DisplayGitDecoration>,
    pub(super) git_inline_decorations: Vec<labonair_editor::git::DisplayGitInlineDecoration>,
    pub(super) visible_diagnostics: Vec<labonair_editor::language_services::Diagnostic>,
    pub(super) diagnostic_decorations: Vec<DisplayDiagnostic>,
    pub(super) semantic_decorations: Vec<DisplaySemanticToken>,
    pub(super) document_color_decorations: Vec<DisplayDocumentColor>,
    pub(super) sel: Option<(Position, Position)>,
    pub(super) selections: SelectionSet,
    pub(super) cursor: Position,
    pub(super) bracket_pair_positions: Option<[Position; 2]>,
    pub(super) palette: EditorPalette,
    pub(super) ui_palette: Palette,
    pub(super) rename_input: Option<Entity<InputState>>,
    pub(super) go_to_line_input: Option<Entity<InputState>>,
    pub(super) workspace_symbol_input: Option<Entity<InputState>>,
    pub(super) emmet_input: Option<Entity<InputState>>,
    pub(super) symbols: Arc<[labonair_editor::DocumentSymbol]>,
    pub(super) fold_candidates: Vec<FoldRange>,
    pub(super) sticky_context: Option<String>,
    pub(super) sticky_height: f32,
    pub(super) ruler_columns: Vec<usize>,
    pub(super) selection_highlights: Vec<Match>,
    pub(super) rounded_selection: bool,
    pub(super) diagnostics_enabled: bool,
    pub(super) inline_diagnostics_enabled: bool,
    pub(super) code_lens_enabled: bool,
}

impl EditorView {
    pub(super) fn render_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RenderFrame {
        if self.lsp.synced_server_status != Some(self.lsp.snapshot.status) {
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                weak.update(cx, |this, cx| this.sync_language_server_activity(cx))
                    .ok();
            });
        }
        self.ensure_rename_input(window, cx);
        self.ensure_go_to_line_input(window, cx);
        self.ensure_workspace_symbol_input(window, cx);
        self.ensure_emmet_input(window, cx);
        let theme = self.theme.read(cx);
        let colors = theme.theme().editor_surface();
        let bg = theme.editor_background();
        let fg = colors.foreground;
        let muted = theme.muted_foreground();
        let accent = theme.accent();
        let selection_bg = theme.theme().interaction.selection;
        let gutter_bg = colors.gutter_background;
        let font = theme.buffer_font();
        let font_px = self.effective_font_size(cx) as f32;
        let line_h = theme.line_height_px(FontRole::Editor, font_px);

        let font_id = cx.text_system().resolve_font(&font);
        let char_w = cx
            .text_system()
            .ch_advance(font_id, px(font_px))
            .map(f32::from)
            .unwrap_or(font_px * 0.6)
            .max(1.0);
        self.metrics = (char_w, line_h);

        let snapshot = self.doc.snapshot();
        self.lsp.snapshot = self.lsp.runtime.snapshot(
            self.doc.language,
            DocumentVersion::from_revision(snapshot.revision()),
            self.lsp.generation,
        );
        let line_count = snapshot.line_count();
        let digits = line_count.to_string().len().max(3);
        self.gutter_width = digits as f32 * char_w + 16.0;
        self.clamp_scroll();

        let display = self.display_snapshot(&snapshot);
        let wrapping = self.display_config().wrap_columns.is_some();
        let first_visual = display.rows.first().map(|row| row.visual_row).unwrap_or(0);
        let scroll_offset_y = self.scroll_offset_y;
        let content_w = (display.viewport.width_columns as f32 * char_w).max(char_w);
        let display_rows = display.rows.clone();
        let visible_lines = display_rows
            .iter()
            .map(|row| row.logical_line())
            .collect::<Vec<_>>();
        let visible_start_line = visible_lines.iter().copied().min().unwrap_or(0);
        let visible_end_line = visible_lines.iter().copied().max().unwrap_or(0);
        let git_decorations =
            if self.prefs.git_gutter() && self.git_snapshot_is_current(&self.git.gutter) {
                self.git.gutter.display_decorations(&snapshot, &display)
            } else {
                Default::default()
            };
        let git_inline_decorations =
            git_inline_decorations_for_view(&self.prefs, &self.git.gutter, &snapshot, &display);
        let service_state = self.lsp.state.snapshot();
        let visible_diagnostics = service_state
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                scrollbar_shows_diagnostic(
                    diagnostic.severity,
                    self.prefs.diagnostics_max_severity(),
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let diagnostic_decorations = if self.diagnostics_enabled() {
            display.diagnostic_decorations(&snapshot, &visible_diagnostics)
        } else {
            Vec::new()
        };
        let semantic_decorations = if self.semantic_tokens_enabled() {
            display.semantic_token_decorations(&snapshot, &service_state.semantic_tokens)
        } else {
            Vec::new()
        };
        let document_color_decorations = if self.prefs.lsp_document_colors()
            != EditorDocumentColorMode::Off
            && service_state.version == DocumentVersion::from_revision(snapshot.revision())
        {
            display.document_color_decorations(&snapshot, &service_state.document_colors)
        } else {
            Vec::new()
        };

        let sel = self.doc.selection();
        let selections = self.doc.selection_set();
        let cursor = self.doc.cursor;
        let bracket_pair_positions = if self.prefs.bracket_matching() {
            matching_bracket_pair(&snapshot, snapshot.position_to_byte(cursor)).map(
                |(first, second)| {
                    [
                        snapshot.byte_to_position(first),
                        snapshot.byte_to_position(second),
                    ]
                },
            )
        } else {
            None
        };
        let gutter_width = self.gutter_width;

        // Syntax highlighting: parse once per revision, keep only the
        // spans covering the visible line range, and repaint with the palette
        // resolved from the active app theme.
        let palette = EditorPalette::resolve(theme.editor_theme(), theme);
        let ui_palette = Palette::from_theme(theme);
        let rename_input = self.lsp.rename_input.clone();
        let go_to_line_input = self.go_to_line_input.clone();
        let workspace_symbol_input = self.lsp.workspace_symbol_input.clone();
        let emmet_input = self.emmet_input.clone();
        let symbols = self.symbols_for_snapshot(&snapshot);
        let syntax_ranges = self.syntax_folding_ranges_for_snapshot(&snapshot);
        let fold_candidates = fold_candidates(
            &self.server_fold_ranges,
            &symbols,
            &syntax_ranges,
            &snapshot,
        );
        let sticky_context = self.sticky_context_label(&symbols);
        let sticky_height = if sticky_context.is_some() { 24.0 } else { 0.0 };
        let ruler_columns = self
            .prefs
            .rulers()
            .split([',', ' ', ';'])
            .filter_map(|value| value.trim().parse::<usize>().ok())
            .filter(|column| *column > 0)
            .collect::<Vec<_>>();
        let visible_start = snapshot.line_start_byte(visible_start_line);
        let visible_end = snapshot
            .line_end_byte(visible_end_line)
            .saturating_add(1)
            .min(snapshot.byte_len());
        self.syntax.update(&snapshot, visible_start..visible_end);
        let selection_highlights = if self.prefs.selection_highlight() {
            self.doc
                .selected_text()
                .map(|text| self.selection_highlights(&snapshot, &text))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let rounded_selection = self.prefs.rounded_selection();

        let diagnostics_enabled = self.diagnostics_enabled();
        let inline_diagnostics_enabled = self.inline_diagnostics_enabled();
        let code_lens_enabled = self.code_lens_enabled();
        RenderFrame {
            colors,
            bg,
            fg,
            muted,
            accent,
            selection_bg,
            gutter_bg,
            font,
            font_px,
            line_h,
            char_w,
            snapshot,
            display,
            wrapping,
            first_visual,
            scroll_offset_y,
            content_w,
            gutter_width,
            git_decorations,
            git_inline_decorations,
            visible_diagnostics,
            diagnostic_decorations,
            semantic_decorations,
            document_color_decorations,
            sel,
            selections,
            cursor,
            bracket_pair_positions,
            palette,
            ui_palette,
            rename_input,
            go_to_line_input,
            workspace_symbol_input,
            emmet_input,
            symbols,
            fold_candidates,
            sticky_context,
            sticky_height,
            ruler_columns,
            selection_highlights,
            rounded_selection,
            diagnostics_enabled,
            inline_diagnostics_enabled,
            code_lens_enabled,
        }
    }
}
