// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Render` for the editor view, composed from the paint-pass modules below.

use super::*;

mod caret;
mod frame;
mod gutter;
mod input_handlers;
mod surface;
mod text_rows;

use frame::RenderFrame;
use surface::BufferSurface;

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.render_frame(window, cx);
        let caret_layers = self.caret_layers(&frame, window, cx);
        let gutter = self.gutter_rows(&frame, cx);
        let text_rows = self.text_rows(&frame, cx);
        let editor_surface = self.text_area(&frame, gutter, text_rows, caret_layers, cx);
        let buffer_surface = self.buffer_surface(&frame, editor_surface, window, cx);
        self.editor_root(&frame, buffer_surface, window, cx)
    }
}

impl EditorView {
    fn editor_root(
        &mut self,
        frame: &RenderFrame,
        buffer_surface: BufferSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let probe = labonair_ui_kit::render_probe::enter("editor", cx);
        let bg = frame.bg;
        let ui_palette = frame.ui_palette;
        let BufferSurface {
            surface: buffer_surface,
            file_status,
        } = buffer_surface;
        div()
            .id("editor")
            .track_focus(&self.focus_handle)
            .key_context(self.keymap_context())
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(bg)
            .when(matches!(self.doc.file_state(), FileState::Conflict), |d| {
                d.child(self.render_conflict_banner(cx))
            })
            .children(self.render_recovery_banner(cx))
            .children(file_status)
            .children(self.render_language_service_status(cx))
            .child(buffer_surface)
            .children(self.render_selection_menu(ui_palette, cx))
            .children(self.render_editor_controls_menu(ui_palette, cx))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_editor_mouse_down))
            .on_mouse_move(cx.listener(Self::on_editor_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            .children(self.render_language_service_overlay(cx))
            .children(self.render_signature_help(cx))
            .children(
                frame
                    .rename_input
                    .as_ref()
                    .map(|input| self.render_rename_dialog(input, ui_palette, window, cx)),
            )
            .children(
                frame
                    .go_to_line_input
                    .as_ref()
                    .map(|input| self.render_go_to_line_dialog(input, ui_palette, window, cx)),
            )
            .children(
                frame.workspace_symbol_input.as_ref().map(|input| {
                    self.render_workspace_symbol_dialog(input, ui_palette, window, cx)
                }),
            )
            .children(
                frame
                    .emmet_input
                    .as_ref()
                    .map(|input| self.render_emmet_dialog(input, ui_palette, window, cx)),
            )
            .children(self.render_hover_tooltip(cx))
            .children(self.render_git_context_menu(cx))
            .children(self.render_text_context_menu(cx))
            .children(self.render_character_palette(window, cx))
            .children(self.render_git_discard_confirmation(cx))
            .on_scroll_wheel(cx.listener(Self::on_editor_scroll_wheel))
            .children(probe)
    }
}
