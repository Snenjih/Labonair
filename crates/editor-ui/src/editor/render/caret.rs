// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Caret and current-line band, mapped through the same display map as the mouse.

use super::super::*;
use super::frame::RenderFrame;

pub(super) struct CaretLayers {
    pub(super) current_line: Option<Div>,
    pub(super) caret: Option<Div>,
}

impl EditorView {
    pub(super) fn caret_layers(
        &mut self,
        frame: &RenderFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CaretLayers {
        let display = &frame.display;
        let cursor = frame.cursor;
        let colors = frame.colors;
        let line_h = frame.line_h;
        let char_w = frame.char_w;
        let first_visual = frame.first_visual;
        let scroll_offset_y = frame.scroll_offset_y;
        self.editor_focused = self.focus_handle.is_focused(window);
        let caret_point = display.position_to_display(cursor);
        // An editor without focus (inactive pane, modal on top) keeps its caret
        // as a non-blinking outline so only the focused editor looks active.
        let caret_active =
            self.focus_handle.contains_focused(window, cx) && window.is_window_active();
        let show_caret = !self.prefs.cursor_blink() || !self.editor_focused || self.cursor_blink_on;
        let caret = show_caret
            .then_some(caret_point)
            .flatten()
            .map(|(visual_row, column)| {
                let cursor_style = if caret_active {
                    effective_cursor_style(&self.prefs, self.vim.as_ref().map(Vim::mode))
                } else {
                    EditorCursorStyle::Hollow
                };
                let (top, width, height, bg_color) = match cursor_style {
                    EditorCursorStyle::Bar => (0.0, 2.0, line_h, colors.caret),
                    EditorCursorStyle::Underline => {
                        ((line_h - 2.0).max(0.0), char_w.max(2.0), 2.0, colors.caret)
                    }
                    EditorCursorStyle::Block => {
                        (0.0, char_w.max(2.0), line_h, colors.caret.opacity(0.6))
                    }
                    EditorCursorStyle::Hollow => {
                        (0.0, char_w.max(2.0), line_h, colors.caret.opacity(0.0))
                    }
                };
                let caret = div()
                    .absolute()
                    .top(px((visual_row.saturating_sub(first_visual) as f32)
                        * line_h
                        - scroll_offset_y
                        + top))
                    .left(px(column as f32 * char_w))
                    .w(px(width))
                    .h(px(height));
                if cursor_style == EditorCursorStyle::Hollow {
                    caret.border_1().border_color(colors.caret)
                } else {
                    caret.bg(bg_color)
                }
            });

        let current_line = (self.prefs.highlight_current_line() && caret_active)
            .then(|| {
                caret_point.map(|(visual_row, _)| {
                    div()
                        .absolute()
                        .top(px((visual_row.saturating_sub(first_visual) as f32)
                            * line_h
                            - scroll_offset_y))
                        .left(px(0.0))
                        .right(px(0.0))
                        .h(px(line_h))
                        .bg(colors.active_line)
                })
            })
            .flatten();
        CaretLayers {
            current_line,
            caret,
        }
    }
}
