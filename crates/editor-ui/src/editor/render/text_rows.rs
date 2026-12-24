// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Text rows: one absolutely positioned row per visible display row, built
//! from the layers below in paint order.

use super::super::*;
use super::frame::RenderFrame;

impl EditorView {
    pub(super) fn text_rows(&self, frame: &RenderFrame, cx: &mut Context<Self>) -> Vec<Div> {
        frame
            .display
            .rows
            .iter()
            .map(|display_row| self.text_row(frame, display_row, cx))
            .collect()
    }

    fn text_row(
        &self,
        frame: &RenderFrame,
        display_row: &DisplayRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let projection = display_row.text_projection(snapshot);
        let source_content = display_row.text(snapshot);
        let mut row = self.text_row_shell(frame, display_row, cx);
        row = self.column_overlays(frame, display_row, row);
        let text = self.line_text(frame, display_row, &projection, &source_content);
        row = self.decoration_marks(frame, display_row, row);
        row = row.child(text);
        row = self.link_underlines(frame, display_row, row);
        let is_final_text_segment = match display_row.kind {
            DisplayRowKind::Text { end_column, .. } => end_column >= snapshot.line_len(line),
            DisplayRowKind::FoldPlaceholder { .. } => false,
        };
        row = self.code_lens_buttons(frame, display_row, is_final_text_segment, row, cx);
        row = self.error_lens(frame, display_row, is_final_text_segment, row);
        row
    }

    fn text_row_shell(
        &self,
        frame: &RenderFrame,
        display_row: &DisplayRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let first_visual = frame.first_visual;
        let line_h = frame.line_h;
        let scroll_offset_y = frame.scroll_offset_y;
        let font_px = frame.font_px;
        let font = &frame.font;
        let fg = frame.fg;
        let wrapping = frame.wrapping;
        let content_w = frame.content_w;
        let row_top =
            (display_row.visual_row.saturating_sub(first_visual) as f32) * line_h - scroll_offset_y;
        let mut row = div()
            .absolute()
            .top(px(row_top))
            .left(px(0.0))
            .h(px(line_h))
            .flex()
            .items_start()
            .text_size(px(font_px))
            .line_height(px(line_h))
            .font(font.clone())
            .text_color(fg);
        #[cfg(test)]
        if display_row.visual_row == first_visual {
            row = row.debug_selector(|| "editor-first-text-row".to_string());
        }
        row = if wrapping {
            row.w(px(content_w))
        } else {
            row.items_center().whitespace_nowrap()
        };
        row = row.on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                this.text_context_menu = Some(ev.position);
                this.git.context_menu = None;
                this.git.discard_confirmation = None;
                cx.stop_propagation();
                cx.notify();
            }),
        );
        row
    }

    /// Selection, search, indent-guide and whitespace layers, painted in display
    /// columns so wrapped rows and horizontal scrolling share one coordinate system.
    fn column_overlays(&self, frame: &RenderFrame, display_row: &DisplayRow, mut row: Div) -> Div {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let display = &frame.display;
        let char_w = frame.char_w;
        let line_h = frame.line_h;
        let font_px = frame.font_px;
        let colors = frame.colors;
        let accent = frame.accent;
        let selection_bg = frame.selection_bg;
        let sel = frame.sel;
        let selections = &frame.selections;
        let selection_highlights = &frame.selection_highlights;
        let rounded_selection = frame.rounded_selection;
        // Selection and search highlights are painted in display columns,
        // so wrapped rows and horizontal scrolling share one coordinate system.
        if let DisplayRowKind::Text {
            start_column,
            end_column,
            ..
        } = display_row.kind
        {
            let first_visible_column = start_column.saturating_add(display.viewport.left_column);
            if self.prefs.inlay_show_background() {
                for hint in &display_row.inline_hints {
                    let hint_width = hint.label.chars().count()
                        + usize::from(hint.padding_left)
                        + usize::from(hint.padding_right);
                    let hint_column = hint
                        .display_column
                        .saturating_sub(display.viewport.left_column);
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(hint_column as f32 * char_w))
                            .top(px(2.0))
                            .w(px((hint_width as f32 * char_w).max(2.0)))
                            .h(px((line_h - 4.0).max(1.0)))
                            .rounded(px(2.0))
                            .bg(accent.opacity(0.1)),
                    );
                }
            }
            for column in display_row
                .indent_guides
                .iter()
                .copied()
                .filter(|column| *column >= first_visible_column)
            {
                row = row.child(
                    div()
                        .absolute()
                        .left(px(
                            column.saturating_sub(first_visible_column) as f32 * char_w
                        ))
                        .top_0()
                        .w(px(1.0))
                        .h(px(line_h))
                        .bg(colors.indent_guide),
                );
            }
            for matched in selection_highlights {
                if line < matched.start.line || line > matched.end.line {
                    continue;
                }
                let match_start = if line == matched.start.line {
                    matched.start.column
                } else {
                    0
                };
                let match_end = if line == matched.end.line {
                    matched.end.column
                } else {
                    snapshot.line_len(line)
                };
                let lo = match_start.max(start_column);
                let hi = match_end.min(end_column);
                if hi > lo {
                    let (display_start, display_end) = source_span_display_columns(
                        display_row,
                        line,
                        lo..hi,
                        start_column,
                        display.viewport.left_column,
                    );
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(display_start as f32 * char_w))
                            .top_0()
                            .w(px(((display_end.saturating_sub(display_start)) as f32
                                * char_w)
                                .max(2.0)))
                            .h(px(line_h))
                            .bg(colors.selection_match),
                    );
                }
            }
            if let Some(selection) = sel {
                if let Some((start, end)) =
                    selection_columns_on_line(selection, line, snapshot.line_len(line))
                {
                    let lo = start.max(start_column);
                    let hi = end.min(end_column);
                    if hi > lo {
                        let (display_start, display_end) = source_span_display_columns(
                            display_row,
                            line,
                            lo..hi,
                            start_column,
                            display.viewport.left_column,
                        );
                        let selection = div()
                            .absolute()
                            .left(px(display_start as f32 * char_w))
                            .top_0()
                            .w(px(((display_end.saturating_sub(display_start)) as f32
                                * char_w)
                                .max(2.0)))
                            .h(px(line_h));
                        let selection = if rounded_selection {
                            selection.rounded(px(2.0))
                        } else {
                            selection
                        };
                        row = row.child(selection.bg(selection_bg));
                    }
                }
            }
            if let Some(search) = &self.find.search {
                for matched in &search.matches {
                    if matched.start.line != line || matched.end.line != line {
                        continue;
                    }
                    let lo = matched.start.column.max(start_column);
                    let hi = matched.end.column.min(end_column);
                    if hi > lo {
                        let (display_start, display_end) = source_span_display_columns(
                            display_row,
                            line,
                            lo..hi,
                            start_column,
                            display.viewport.left_column,
                        );
                        row = row.child(
                            div()
                                .absolute()
                                .left(px(display_start as f32 * char_w))
                                .top_0()
                                .w(px(((display_end.saturating_sub(display_start)) as f32
                                    * char_w)
                                    .max(2.0)))
                                .h(px(line_h))
                                .bg(if search.active_match_is(*matched) {
                                    colors.search_match_active
                                } else {
                                    colors.search_match
                                }),
                        );
                    }
                }
            }
            for token in display.whitespace_tokens(snapshot, display_row, selections) {
                let marker_column = snapshot.byte_to_position(token.range.start).column;
                if marker_column < start_column || marker_column >= end_column {
                    continue;
                }
                let display_column = display_row
                    .display_column_for_source_position(Position::new(line, marker_column))
                    .unwrap_or_else(|| marker_column.saturating_sub(start_column))
                    .saturating_sub(display.viewport.left_column);
                row = row.child(
                    div()
                        .absolute()
                        .left(px(display_column as f32 * char_w + 2.0))
                        .top(px(line_h * 0.25))
                        .text_size(px((font_px * 0.55).max(5.0)))
                        .text_color(colors.invisible)
                        .child(SharedString::from(token.marker.to_string())),
                );
            }
        }
        row
    }

    /// Syntax-highlighted line text.
    fn line_text(
        &self,
        frame: &RenderFrame,
        display_row: &DisplayRow,
        projection: &DisplayTextProjection,
        source_content: &str,
    ) -> AnyElement {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let colors = frame.colors;
        let muted = frame.muted;
        let palette = &frame.palette;
        let bracket_pair_positions = frame.bracket_pair_positions;
        let wrapping = frame.wrapping;
        let content_w = frame.content_w;
        let line_h = frame.line_h;
        let full_line = matches!(
            display_row.kind,
            DisplayRowKind::Text { start_column: 0, end_column, .. } if end_column == snapshot.line_len(line)
        );
        let runs = full_line.then(|| self.syntax.line_runs(snapshot, line));
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        for position in bracket_pair_positions
            .into_iter()
            .flatten()
            .filter(|position| position.line == line)
        {
            if let Some(range) =
                projection.project_source_range(position.column, position.column.saturating_add(1))
            {
                highlights.push((
                    range,
                    HighlightStyle {
                        background_color: Some(colors.bracket_match),
                        ..Default::default()
                    },
                ));
            }
        }
        let mut byte = 0usize;
        for run in runs.as_deref().unwrap_or_default() {
            let len = run.text.len();
            if let Some(kind) = run.kind {
                let start_column = source_content[..byte].chars().count();
                let end_column = source_content[..byte + len].chars().count();
                let range = projection.project_source_range(start_column, end_column);
                if let Some(range) = range {
                    highlights.push((
                        range,
                        HighlightStyle {
                            color: Some(palette.color(kind)),
                            ..Default::default()
                        },
                    ));
                }
            }
            byte += len;
        }
        highlights.extend(projection.inlay_hint_ranges.iter().cloned().map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(muted),
                    ..Default::default()
                },
            )
        }));
        let text = if highlights.is_empty() {
            div()
                .child(SharedString::from(projection.text.clone()))
                .into_any_element()
        } else {
            StyledText::new(SharedString::from(projection.text.clone()))
                .with_highlights(highlights)
                .into_any_element()
        };
        if wrapping {
            div()
                .w(px(content_w))
                .line_height(px(line_h))
                .child(text)
                .into_any_element()
        } else {
            text
        }
    }

    /// Semantic-token, document-colour, diagnostic and inline-git marks.
    fn decoration_marks(&self, frame: &RenderFrame, display_row: &DisplayRow, mut row: Div) -> Div {
        let char_w = frame.char_w;
        let line_h = frame.line_h;
        let accent = frame.accent;
        let ui_palette = frame.ui_palette;
        let semantic_decorations = &frame.semantic_decorations;
        let document_color_decorations = &frame.document_color_decorations;
        let diagnostic_decorations = &frame.diagnostic_decorations;
        let git_inline_decorations = &frame.git_inline_decorations;
        for token in semantic_decorations
            .iter()
            .filter(|token| token.visual_row == display_row.visual_row)
        {
            let token_color = if token.token_type.contains("type") {
                ui_palette.info
            } else if token.token_type.contains("function") {
                ui_palette.warning
            } else {
                ui_palette.selected_accent
            };
            row = row.child(
                div()
                    .absolute()
                    .left(px(token.start_column as f32 * char_w))
                    .bottom_0()
                    .w(px(
                        token.end_column.saturating_sub(token.start_column).max(1) as f32 * char_w,
                    ))
                    .h(px(1.0))
                    .bg(token_color.opacity(0.65)),
            );
        }
        for decoration in document_color_decorations
            .iter()
            .filter(|color| color.visual_row == display_row.visual_row)
        {
            let color_value = decoration.color;
            let packed_rgb = (u32::from(color_value.red) << 16)
                | (u32::from(color_value.green) << 8)
                | u32::from(color_value.blue);
            let color: gpui::Hsla = gpui::rgb(packed_rgb).into();
            let color = color.opacity(f32::from(color_value.alpha) / 255.0);
            let start = decoration.start_column as f32 * char_w;
            let width = (decoration.end_column - decoration.start_column) as f32 * char_w;
            match self.prefs.lsp_document_colors() {
                EditorDocumentColorMode::Off => {}
                EditorDocumentColorMode::Inline => {
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(start))
                            .top_0()
                            .w(px(width))
                            .h(px(line_h))
                            .bg(color.opacity(0.2)),
                    );
                }
                EditorDocumentColorMode::Inlay => {
                    let size = char_w.min(line_h);
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(
                                decoration.end_column as f32 * char_w + (char_w - size) * 0.5
                            ))
                            .top(px((line_h - size) * 0.5))
                            .w(px(size))
                            .h(px(size))
                            .rounded(px(2.0))
                            .border_1()
                            .border_color(ui_palette.border)
                            .bg(color),
                    );
                }
            }
        }
        for diagnostic in diagnostic_decorations
            .iter()
            .filter(|diagnostic| diagnostic.visual_row == display_row.visual_row)
        {
            let (diagnostic_color, underline_height) = match diagnostic.severity {
                labonair_editor::language_services::DiagnosticSeverity::Error => {
                    (ui_palette.error, 2.0)
                }
                labonair_editor::language_services::DiagnosticSeverity::Warning => {
                    (ui_palette.warning, 1.5)
                }
                labonair_editor::language_services::DiagnosticSeverity::Information
                | labonair_editor::language_services::DiagnosticSeverity::Hint => {
                    (ui_palette.info, 1.0)
                }
            };
            row = row.child(
                div()
                    .absolute()
                    .left(px(diagnostic.start_column as f32 * char_w))
                    .bottom_0()
                    .w(px((diagnostic
                        .end_column
                        .saturating_sub(diagnostic.start_column)
                        .max(1) as f32)
                        * char_w))
                    .h(px(underline_height))
                    .bg(diagnostic_color.opacity(0.9)),
            );
        }
        for decoration in git_inline_decorations
            .iter()
            .filter(|decoration| decoration.visual_row == display_row.visual_row)
        {
            let color = match decoration.kind {
                labonair_editor::git::GitInlineChangeKind::Inserted => accent.opacity(0.55),
                labonair_editor::git::GitInlineChangeKind::Replaced => accent.opacity(0.7),
                labonair_editor::git::GitInlineChangeKind::Deleted => accent.opacity(0.45),
            };
            let width = if decoration.start_column == decoration.end_column {
                3.0
            } else {
                ((decoration.end_column - decoration.start_column) as f32 * char_w).max(3.0)
            };
            row = row.child(
                div()
                    .absolute()
                    .left(px(decoration.start_column as f32 * char_w))
                    .bottom_0()
                    .w(px(width))
                    .h(px(2.0))
                    .bg(color),
            );
        }
        row
    }

    fn link_underlines(&self, frame: &RenderFrame, display_row: &DisplayRow, mut row: Div) -> Div {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let display = &frame.display;
        let char_w = frame.char_w;
        let accent = frame.accent;
        for link in self
            .lsp
            .document_links
            .iter()
            .filter(|link| link.range.start.line == line && link.range.end.line == line)
        {
            let start = link.range.start.to_position(snapshot);
            let end = link.range.end.to_position(snapshot);
            let start_column = display_row
                .display_column_for_source_position(start)
                .unwrap_or(start.column)
                .saturating_sub(display.viewport.left_column);
            let end_column = display_row
                .display_column_for_source_position(end)
                .unwrap_or(end.column)
                .saturating_sub(display.viewport.left_column);
            let width = end_column.saturating_sub(start_column) as f32 * char_w;
            if width > 0.0 {
                row = row.child(
                    div()
                        .absolute()
                        .left(px(start_column as f32 * char_w))
                        .bottom_0()
                        .w(px(width))
                        .h(px(1.0))
                        .bg(accent.opacity(0.85)),
                );
            }
        }
        row
    }

    fn code_lens_buttons(
        &self,
        frame: &RenderFrame,
        display_row: &DisplayRow,
        is_final_text_segment: bool,
        mut row: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let display = &frame.display;
        let char_w = frame.char_w;
        let line_h = frame.line_h;
        let ui_palette = frame.ui_palette;
        let code_lens_enabled = frame.code_lens_enabled;
        if is_final_text_segment && code_lens_enabled {
            let display_end = display_row
                .display_column_for_source_position(Position::new(line, snapshot.line_len(line)))
                .unwrap_or(snapshot.line_len(line))
                .saturating_sub(display.viewport.left_column);
            let mut left = (display_end as f32 * char_w + 8.0).max(0.0);
            for (index, lens) in self
                .lsp
                .code_lenses
                .iter()
                .enumerate()
                .filter(|(_, lens)| lens.range.start.line == line)
            {
                let Some(command) = lens.command.clone() else {
                    continue;
                };
                let title = command.title.clone();
                let tooltip = format!("Run Code Lens: {title}");
                let width = (title.chars().count() as f32 * char_w * 0.7 + 18.0).max(32.0);
                row = row.child(
                    button(
                        ("editor-code-lens", index),
                        ui_palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .child(title)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.execute_code_lens(command.clone(), cx);
                    }))
                    .absolute()
                    .left(px(left))
                    .top_0()
                    .h(px(line_h)),
                );
                left += width;
            }
        }
        row
    }

    fn error_lens(
        &self,
        frame: &RenderFrame,
        display_row: &DisplayRow,
        is_final_text_segment: bool,
        mut row: Div,
    ) -> Div {
        let line = display_row.logical_line();
        let snapshot = &frame.snapshot;
        let display = &frame.display;
        let char_w = frame.char_w;
        let line_h = frame.line_h;
        let font_px = frame.font_px;
        let content_w = frame.content_w;
        let ui_palette = frame.ui_palette;
        let diagnostics_enabled = frame.diagnostics_enabled;
        let inline_diagnostics_enabled = frame.inline_diagnostics_enabled;
        let visible_diagnostics = &frame.visible_diagnostics;
        if inline_diagnostics_enabled
            && diagnostics_enabled
            && self.error_lens_revision == Some(snapshot.revision())
            && is_final_text_segment
        {
            let max_severity = self.prefs.diagnostics_max_severity();
            if let Some((severity, message)) =
                error_lens_for_line(visible_diagnostics, line, |severity| {
                    scrollbar_shows_diagnostic(severity, max_severity)
                })
            {
                let line_length = snapshot.line_len(line);
                let (row_start, _) = match display_row.kind {
                    DisplayRowKind::Text {
                        start_column,
                        end_column,
                        ..
                    } => (start_column, end_column),
                    DisplayRowKind::FoldPlaceholder { .. } => (0, 0),
                };
                let source_end = display_row
                    .display_column_for_source_position(Position::new(line, line_length))
                    .unwrap_or_else(|| line_length.saturating_sub(row_start));
                let trailing_hint_width = display_row
                    .inline_hints
                    .iter()
                    .filter(|hint| hint.source_column == line_length)
                    .map(|hint| {
                        hint.label.chars().count()
                            + usize::from(hint.padding_left)
                            + usize::from(hint.padding_right)
                    })
                    .sum::<usize>();
                let minimum_column =
                    (self.prefs.error_lens_minimum_column() as usize).saturating_sub(row_start);
                let lens_column = source_end
                    .saturating_add(trailing_hint_width)
                    .max(minimum_column);
                let left = (lens_column as f32 * char_w
                    - display.viewport.left_column as f32 * char_w
                    + self.prefs.error_lens_spacing() as f32 * font_px)
                    .max(0.0);
                let available = (content_w - left).max(0.0);
                if available > 0.0 {
                    let lens_color = match severity {
                        labonair_editor::language_services::DiagnosticSeverity::Error => {
                            ui_palette.error
                        }
                        labonair_editor::language_services::DiagnosticSeverity::Warning => {
                            ui_palette.warning
                        }
                        labonair_editor::language_services::DiagnosticSeverity::Information
                        | labonair_editor::language_services::DiagnosticSeverity::Hint => {
                            ui_palette.info
                        }
                    };
                    row = row.child(
                        div()
                            .absolute()
                            .left(px(left))
                            .top_0()
                            .h(px(line_h))
                            .max_w(px(available))
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_size(px((font_px * 0.85).max(8.0)))
                            .text_color(lens_color.opacity(0.9))
                            .child(SharedString::from(message)),
                    );
                }
            }
        }
        row
    }
}

/// Display columns of the source span `lo..hi` on `line`, relative to the
/// horizontally scrolled viewport. Falls back to the column offset inside the
/// row when the span is not projected.
fn source_span_display_columns(
    display_row: &DisplayRow,
    line: usize,
    span: std::ops::Range<usize>,
    start_column: usize,
    left_column: usize,
) -> (usize, usize) {
    let column = |source: usize| {
        display_row
            .display_column_for_source_position(Position::new(line, source))
            .unwrap_or_else(|| source.saturating_sub(start_column))
            .saturating_sub(left_column)
    };
    (column(span.start), column(span.end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped_rows() -> Vec<DisplayRow> {
        let document = Document::from_file("t.rs".into(), "abcdef", 1);
        DisplayMap::build(
            &document.snapshot(),
            Viewport {
                height_rows: 8,
                ..Default::default()
            },
            DisplayConfig {
                wrap_columns: Some(3),
                ..Default::default()
            },
            &[],
        )
        .rows
    }

    #[test]
    fn span_columns_are_relative_to_the_wrapped_row() {
        let rows = wrapped_rows();
        assert_eq!(source_span_display_columns(&rows[1], 0, 3..5, 3, 0), (0, 2));
    }

    #[test]
    fn span_columns_shift_left_with_horizontal_scroll_and_saturate() {
        let rows = wrapped_rows();
        assert_eq!(source_span_display_columns(&rows[1], 0, 3..5, 3, 1), (0, 1));
        assert_eq!(source_span_display_columns(&rows[0], 0, 0..2, 0, 5), (0, 0));
    }
}
