// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The text area (gutter, text, caret, scrollbars, rulers, sticky label) and the
//! buffer surface that hosts it next to preview, search bar, minimap and outline.

use super::super::*;
use super::frame::RenderFrame;

use super::caret::CaretLayers;

/// The editor body plus the file-status row that renders above it.
pub(super) struct BufferSurface {
    pub(super) surface: Div,
    pub(super) file_status: Option<AnyElement>,
}

impl EditorView {
    pub(super) fn text_area(
        &mut self,
        frame: &RenderFrame,
        gutter: Vec<Div>,
        text_rows: Vec<Div>,
        caret_layers: CaretLayers,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let CaretLayers {
            current_line,
            caret,
        } = caret_layers;
        let display = &frame.display;
        let gutter_bg = frame.gutter_bg;
        let gutter_width = frame.gutter_width;
        let sticky_height = frame.sticky_height;
        let ui_palette = frame.ui_palette;
        let line_h = frame.line_h;
        let char_w = frame.char_w;
        let font = &frame.font;
        let snapshot = &frame.snapshot;
        let ruler_columns = &frame.ruler_columns;
        let sticky_context = frame.sticky_context.clone();
        let weak = cx.weak_entity();
        let probe = canvas(
            move |bounds, _window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.bounds != Some(bounds) {
                        this.bounds = Some(bounds);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let mut text_area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(probe)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(gutter_bg)
                    .w(px(gutter_width))
                    .children(gutter),
            )
            .child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .bottom_0()
                    .left(px(gutter_width))
                    .right_0()
                    .overflow_hidden()
                    .cursor_text()
                    .children(current_line)
                    .children(text_rows)
                    .children(caret),
            )
            .child(self.render_scrollbars(display, ui_palette, sticky_height, cx));
        if snapshot.byte_len() == 0 {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .left(px(gutter_width + 12.0))
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(ui_palette.muted)
                    .child("Empty file · start typing"),
            );
        }
        for column in ruler_columns {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top(px(sticky_height))
                    .bottom_0()
                    .left(px(
                        (*column as f32 - display.viewport.left_column as f32) * char_w
                    ))
                    .w(px(1.0))
                    .bg(ui_palette.border.opacity(0.7)),
            );
        }
        if let Some(label) = sticky_context {
            text_area = text_area.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(gutter_width))
                    .right_0()
                    .h(px(sticky_height))
                    .flex()
                    .items_center()
                    .px_2()
                    .bg(ui_palette.card.opacity(0.96))
                    .border_b_1()
                    .border_color(ui_palette.border)
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(ui_palette.muted)
                    .font(font.clone())
                    .child(SharedString::from(label)),
            );
        }

        text_area.into_any_element()
    }

    pub(super) fn buffer_surface(
        &mut self,
        frame: &RenderFrame,
        editor_surface: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BufferSurface {
        let display = &frame.display;
        let snapshot = &frame.snapshot;
        let ui_palette = frame.ui_palette;
        let symbols = &frame.symbols;
        let preview_active = self.preview_active();
        let preview_view = if preview_active {
            self.sync_preview(self.active_group(), cx)
        } else {
            None
        };
        let file_status = if preview_active {
            None
        } else {
            self.render_file_status(cx)
        };
        let show_text_area = !preview_active && self.should_render_text_area();
        let minimap = minimap_policy_visible(
            self.minimap_visibility(),
            self.prefs.minimap_display_in(),
            self.editor_focused,
            display.total_rows > display.viewport.height_rows,
        );
        let minimap_width = minimap_width_pixels(self.prefs.minimap_max_width_columns());
        let mut buffer_surface = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0();
        if self.prefs.toolbar_quick_actions()
            && self.find.buffer_search_open
            && !self.preview_active()
        {
            buffer_surface =
                buffer_surface.children(self.render_buffer_search_bar(ui_palette, window, cx));
        }
        if let Some(preview_view) = preview_view {
            buffer_surface = buffer_surface.child(
                div()
                    .id("editor-preview-surface")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(preview_view),
            );
        }
        if show_text_area {
            let mut editor_surface_container = div().relative().flex().flex_1().min_w_0().min_h_0();
            if minimap {
                editor_surface_container = editor_surface_container.pr(px(minimap_width));
            }
            editor_surface_container = editor_surface_container.child(editor_surface);
            if minimap {
                editor_surface_container = editor_surface_container
                    .child(self.render_minimap(snapshot, display, ui_palette, cx));
            }
            buffer_surface = buffer_surface.child(editor_surface_container);
        }
        if self.prefs.show_outline() || self.outline_open {
            buffer_surface = buffer_surface.child(self.render_outline(symbols, ui_palette, cx));
        }
        BufferSurface {
            surface: buffer_surface,
            file_status,
        }
    }
}
