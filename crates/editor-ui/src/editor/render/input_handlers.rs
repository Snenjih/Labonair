// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pointer and wheel handlers of the editor root element.

use super::super::*;

impl EditorView {
    pub(super) fn on_editor_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_active()
            || !self
                .bounds
                .is_some_and(|bounds| bounds.contains(&ev.position))
        {
            return;
        }
        let multi_cursor = multi_cursor_modifier_active(
            self.prefs.multi_cursor_modifier(),
            ev.modifiers.alt,
            ev.modifiers.control,
            ev.modifiers.platform,
        );
        if (ev.modifiers.platform || ev.modifiers.control) && !multi_cursor {
            let position = self.position_at(ev.position);
            let target = self
                .document_link_at_position(position)
                .and_then(|link| link.target.clone());
            if let (Some(target), Some(navigate)) =
                (target, self.lsp.document_link_navigator.clone())
            {
                navigate(target, window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        window.focus(&self.focus_handle);
        if !self.begin_text_drag(ev.position, ev.modifiers.shift, multi_cursor) {
            self.begin_selection_drag(ev.position, ev.modifiers.shift, multi_cursor);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn on_editor_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.pressed_button == Some(MouseButton::Left) && self.text_drag.is_some() {
            self.update_text_drag(ev.position);
            cx.notify();
        } else if ev.pressed_button == Some(MouseButton::Left) && self.selection_drag.is_some() {
            self.update_selection_drag(ev.position);
            cx.notify();
        } else if self.selection_drag.is_none() && self.text_drag.is_none() {
            self.update_hover(ev.position, cx);
            let position = self.position_at(ev.position);
            self.schedule_language_hover(position, cx);
        }
    }

    pub(super) fn on_editor_mouse_up(
        &mut self,
        ev: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_text_drag(ev.position, cx);
        self.finish_selection_drag();
        cx.notify();
    }

    pub(super) fn on_editor_scroll_wheel(
        &mut self,
        ev: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dy, discrete_wheel) = match ev.delta {
            gpui::ScrollDelta::Lines(p) => (p.y, true),
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.y) / self.metrics.1.max(1.0), false),
        };
        if should_zoom_font_on_scroll(
            self.prefs.mouse_wheel_zoom(),
            ev.modifiers.platform,
            ev.modifiers.control,
        ) {
            let steps = font_zoom_steps(&mut self.font_zoom_remainder, dy);
            self.adjust_font_size(steps, cx);
            cx.stop_propagation();
            let _ = window;
            return;
        }
        self.font_zoom_remainder = 0.0;
        let delta_pixels = scroll_wheel_pixel_delta(
            dy,
            ev.modifiers.alt,
            self.prefs.scroll_sensitivity(),
            self.prefs.fast_scroll_sensitivity(),
            self.metrics.1,
        );
        if delta_pixels != 0.0 {
            if discrete_wheel {
                self.scroll_by_wheel_pixels(-delta_pixels, window, cx);
            } else {
                self.scroll_by_pixels(-delta_pixels, cx);
            }
        }
    }
}
