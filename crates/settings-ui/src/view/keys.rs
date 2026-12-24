// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Keyboard handling of the settings view.

use super::*;

impl SettingsView {
    pub(crate) fn on_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();
        if ks.modifiers.platform && matches!(key, "[" | "]") {
            self.step_visited(if key == "[" { -1 } else { 1 }, cx);
            cx.stop_propagation();
            return;
        }
        // A full-page owner surface (Hosts) handles its own keys; only Escape
        // (when the surface left it unhandled) is Settings navigation.
        if key != "escape" && self.full_page_active() {
            return;
        }
        // A searchable dropdown owns its keyboard (typing, arrows, Enter, Esc);
        // swallowing keys here would block text entry into its search field.
        if self
            .dropdown
            .as_ref()
            .is_some_and(|m| m.options.len() > SELECT_SEARCH_THRESHOLD)
        {
            return;
        }
        if self.dropdown.is_some() {
            match key {
                "escape" => {
                    self.dropdown = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                    let mut highlighted = None;
                    if let Some(menu) = self.dropdown.as_mut() {
                        if let Some(index) =
                            select_menu_next_index(menu.highlighted, menu.options.len(), key)
                        {
                            menu.highlighted = index;
                            highlighted = Some(index);
                        }
                    }
                    if let Some(highlighted) = highlighted {
                        self.select_list.scroll_to_reveal_item(highlighted);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "space" => {
                    let Some(menu) = self.dropdown.take() else {
                        return;
                    };
                    let Some((token, _)) = menu.options.get(menu.highlighted).cloned() else {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    };
                    let value = if menu.default_sentinel.as_ref() == Some(&token) {
                        String::new()
                    } else {
                        token.to_string()
                    };
                    self.set_field_value(menu.key, Value::String(value), cx);
                    cx.stop_propagation();
                    return;
                }
                "tab" => {
                    self.dropdown = None;
                    cx.notify();
                    return;
                }
                _ => {
                    cx.stop_propagation();
                    return;
                }
            }
        }
        // A real text input owns character editing. The view only handles
        // Escape so an active edit can be cancelled without leaking the event
        // into Settings navigation.
        if self.text_input_key.is_some() {
            if key == "escape" {
                self.cancel_text_input(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.number_input_key.is_some() {
            if key == "escape" {
                self.cancel_number_input(cx);
            }
            cx.stop_propagation();
            return;
        }

        match key {
            // Esc clears an active query first (task step 5); only closes
            // the window once the query is already empty.
            "escape" => {
                if !self.search.is_empty() {
                    self.search.clear();
                    self.search_results.clear();
                    self.search_selected = 0;
                    cx.notify();
                } else {
                    self.request_close(window, cx);
                }
            }
            // The native InputState normally consumes this as an action before
            // this ancestor keydown handler runs. Keep the view-level fallback
            // for the keyboard-first path where the Settings card itself is
            // focused, and accept both deletion key names emitted by GPUI.
            "backspace" | "delete" => {
                self.search.pop();
                self.refresh_search_results(cx);
                cx.notify();
            }
            "down" if !self.search_results.is_empty() => {
                self.search_selected = (self.search_selected + 1) % self.search_results.len();
                cx.notify();
            }
            "up" if !self.search_results.is_empty() => {
                self.search_selected = (self.search_selected + self.search_results.len() - 1)
                    % self.search_results.len();
                cx.notify();
            }
            "enter" => {
                if let Some(row) = self.search_results.get(self.search_selected).copied() {
                    self.activate_search_hit(row.target, cx);
                }
            }
            _ => {
                if self.search_input_focused
                    || ks.modifiers.platform
                    || ks.modifiers.control
                    || ks.modifiers.alt
                {
                    return;
                }
                if let Some(ch) = char_of(ks) {
                    self.search.push_str(&ch);
                    self.refresh_search_results(cx);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }
}
