// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Line-number gutter rows: numbers, fold markers and git hunk markers.

use super::super::*;
use super::frame::RenderFrame;

impl EditorView {
    /// Line-number visibility follows the editor preferences; Vim's
    /// `:set number` overrides them while Vim mode is on.
    pub(super) fn gutter_rows(&self, frame: &RenderFrame, cx: &mut Context<Self>) -> Vec<Div> {
        let colors = frame.colors;
        let accent = frame.accent;
        let font = &frame.font;
        let font_px = frame.font_px;
        let line_h = frame.line_h;
        let first_visual = frame.first_visual;
        let scroll_offset_y = frame.scroll_offset_y;
        let gutter_width = frame.gutter_width;
        let cursor = frame.cursor;
        let git_decorations = &frame.git_decorations;
        let fold_candidates = &frame.fold_candidates;
        let ui_palette = frame.ui_palette;
        let snapshot = &frame.snapshot;
        frame
            .display
            .rows
            .iter()
            .map(|display_row| {
                let line = display_row.logical_line();
                let on_cursor = line == cursor.line;
                let git_marker = git_decorations
                    .iter()
                    .find(|decoration| decoration.visual_row == display_row.visual_row);
                let continuation = display_row.continuation;
                let label = if continuation {
                    String::new()
                } else if let Some(number) = display_row.relative_line_number {
                    number.to_string()
                } else {
                    display_row
                        .line_number
                        .map_or_else(String::new, |n| n.to_string())
                };
                let row_top = (display_row.visual_row.saturating_sub(first_visual) as f32) * line_h
                    - scroll_offset_y;
                let mut row = div()
                    .absolute()
                    .top(px(row_top))
                    .left_0()
                    .w(px(gutter_width))
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(8.0))
                    .text_size(px(font_px))
                    .font(font.clone())
                    .text_color(if on_cursor {
                        colors.active_line_number
                    } else {
                        colors.line_number
                    })
                    .child(SharedString::from(
                        if matches!(display_row.kind, DisplayRowKind::FoldPlaceholder { .. }) {
                            format!("› {label}")
                        } else {
                            label
                        },
                    ));
                if !continuation {
                    if let Some(marker) = fold_marker_for_line(fold_candidates, &self.folds, line) {
                        let fold_view = cx.entity();
                        let fold_icon = if marker.folded {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        };
                        let fold_tooltip = if marker.folded {
                            "Expand folded region"
                        } else {
                            "Fold region"
                        };
                        row = row.child(
                            button(
                                ("editor-fold-marker", line),
                                ui_palette,
                                ButtonVariant::Subtle,
                                ButtonSize::IconXs,
                            )
                            .tab_index(0)
                            .tooltip(move |window, cx| Tooltip::new(fold_tooltip).build(window, cx))
                            .child(fold_icon.svg(ui_palette.muted).size(px(14.0)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _: &MouseDownEvent, _window, cx| {
                                    cx.stop_propagation()
                                }),
                            )
                            .on_click(move |_, _, cx| {
                                fold_view.update(cx, |this, cx| {
                                    this.toggle_fold_range(marker.range, cx);
                                });
                            }),
                        );
                    }
                }
                if let Some(decoration) = git_marker {
                    let marker_color = match decoration.status {
                        GitHunkStatus::Added | GitHunkStatus::Untracked => accent,
                        GitHunkStatus::Modified => accent.opacity(0.75),
                        GitHunkStatus::Deleted => accent.opacity(0.45),
                    };
                    row = row.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(px(3.0))
                            .h(px(line_h))
                            .bg(marker_color),
                    );
                    let hunk_id = decoration.hunk_id.clone();
                    let revision = snapshot.revision();
                    row = row.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                            this.git.context_menu = Some((ev.position, hunk_id.clone(), revision));
                            this.git.discard_confirmation = None;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                }
                row
            })
            .collect()
    }
}
