// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Search, text and number inputs and the theme colour picker.

use super::*;

impl SettingsView {
    /// Create the real search input once the native window has a `Window`.
    /// `InputState` owns selection, clipboard, IME, and undo/redo behavior;
    /// the view still owns the query and fuzzy-result state.
    pub(crate) fn ensure_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_some() {
            return;
        }
        let input = cx.new(|cx| text_field(window, cx).placeholder("Search settings…"));
        let subscription =
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.search = input.read(cx).value().to_string();
                    this.search_selected = 0;
                    this.refresh_search_results(cx);
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.search_input_focused = true;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.search_input_focused = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(row) = this.search_results.get(this.search_selected).copied() {
                        this.activate_search_hit(row.target, cx);
                        cx.stop_propagation();
                    }
                }
            });
        self.search_input = Some(input);
        self._search_input_subscription = Some(subscription);
    }

    /// Keep the view-level query and the visible `InputState` synchronized
    /// after keyboard navigation or a programmatic search clear.
    pub(crate) fn sync_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.search_input.clone() else {
            return;
        };
        let current = input.read(cx).value().to_string();
        if current == self.search {
            return;
        }
        let query = self.search.clone();
        input.update(cx, |state, cx| state.set_value(query, window, cx));
    }

    /// Create one native UI-kit input per text setting. The entities are
    /// intentionally independent of the virtualized row tree: a row may be
    /// rebuilt as the user scrolls without losing its editing identity.
    pub(crate) fn ensure_text_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields: Vec<(&'static str, String)> = self
            .all_fields
            .iter()
            .filter(|field| matches!(field.control, FieldControl::Text))
            .map(|field| {
                let value = self
                    .field_value(field, cx)
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default();
                (field.json_path, value)
            })
            .collect();

        for (key, initial) in fields {
            if self.text_inputs.contains_key(key) {
                continue;
            }
            let input = cx.new(|cx| {
                let mut state = text_field(window, cx).placeholder("(default)");
                if !initial.is_empty() {
                    state.set_value(initial, window, cx);
                }
                state
            });
            let subscription =
                cx.subscribe(
                    &input,
                    move |this, input, event: &InputEvent, cx| match event {
                        InputEvent::Focus => {
                            if this.text_input_key != Some(key) {
                                this.commit_active_text_input(cx);
                                this.text_input_key = Some(key);
                            }
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => {
                            this.commit_text_input(key, input.read(cx).value().to_string(), cx);
                            cx.stop_propagation();
                        }
                        InputEvent::Blur => {
                            this.commit_text_input(key, input.read(cx).value().to_string(), cx);
                        }
                        _ => {}
                    },
                );
            self.text_inputs.insert(key, input);
            self._text_input_subscriptions.push(subscription);
        }
    }

    /// Update only non-focused native text editors from the merged settings
    /// tree. A focused editor owns its in-progress text until Enter, Blur, or
    /// Escape, so external store notifications cannot overwrite user input.
    pub(crate) fn sync_text_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values: Vec<(&'static str, String)> = self
            .all_fields
            .iter()
            .filter(|field| matches!(field.control, FieldControl::Text))
            .map(|field| {
                let value = self
                    .field_value(field, cx)
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default();
                (field.json_path, value)
            })
            .collect();

        for (key, value) in values {
            if self.text_input_key == Some(key) {
                continue;
            }
            let Some(input) = self.text_inputs.get(key).cloned() else {
                continue;
            };
            if input.read(cx).value() != value {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }

    /// Focus an existing native text editor. The editor's Focus event sets the
    /// active key as well, while this method keeps mouse activation immediate.
    pub(crate) fn begin_text_edit(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_input_key == Some(key) {
            if let Some(input) = self.text_inputs.get(key) {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
            return;
        }
        self.cancel_number_input(cx);
        self.commit_active_text_input(cx);
        let Some(input) = self.text_inputs.get(key).cloned() else {
            return;
        };
        self.text_input_key = Some(key);
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn commit_active_text_input(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.text_input_key else {
            return;
        };
        let value = self
            .text_inputs
            .get(key)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        self.commit_text_input(key, value, cx);
    }

    pub(crate) fn commit_text_input(
        &mut self,
        key: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if self.text_input_key != Some(key) {
            return;
        }
        self.text_input_key = None;
        self.set_field_value(key, Value::String(value.trim().to_owned()), cx);
    }

    pub(crate) fn cancel_text_input(&mut self, cx: &mut Context<Self>) {
        if self.text_input_key.is_none() {
            return;
        }
        self.text_input_key = None;
        cx.notify();
    }

    pub(crate) fn begin_number_edit(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.number_input_key == Some(key) {
            if let Some(input) = &self.number_input {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
            return;
        }
        let Some(field) = self.field_by_path(key).copied() else {
            return;
        };
        let decimals = match field.control {
            FieldControl::Int { .. } => 0,
            FieldControl::Float { .. } => 2,
            _ => return,
        };
        self.cancel_text_input(cx);
        self.cancel_number_input(cx);
        let initial = self
            .field_value(&field, cx)
            .and_then(|value| value.as_f64())
            .map(|value| format!("{value:.decimals$}"))
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut state = text_field(window, cx).placeholder("(default)");
            state.set_value(initial, window, cx);
            state
        });
        let subscription =
            cx.subscribe(
                &input,
                move |this, input, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.commit_number_input(key, input.read(cx).value().to_string(), cx);
                        cx.stop_propagation();
                    }
                    InputEvent::Blur => {
                        this.commit_number_input(key, input.read(cx).value().to_string(), cx);
                    }
                    _ => {}
                },
            );
        input.update(cx, |state, cx| state.focus(window, cx));
        self.number_input = Some(input);
        self.number_input_key = Some(key);
        self._number_input_subscription = Some(subscription);
        cx.notify();
    }

    pub(crate) fn commit_number_input(
        &mut self,
        key: &'static str,
        raw: String,
        cx: &mut Context<Self>,
    ) {
        if self.number_input_key != Some(key) {
            return;
        }
        self.number_input = None;
        self.number_input_key = None;
        self._number_input_subscription = None;

        let Some(field) = self.field_by_path(key).copied() else {
            return;
        };
        let Ok(parsed) = raw.trim().parse::<f64>() else {
            self.notify_error(
                cx,
                "Invalid number",
                format!("Enter a numeric value for {}.", field.meta.title),
            );
            cx.notify();
            return;
        };
        let value = match field.control {
            FieldControl::Int { min, max, .. } => {
                Value::from(parsed.round().clamp(min as f64, max as f64) as i64)
            }
            FieldControl::Float {
                min_centi,
                max_centi,
                ..
            } => {
                let value = (parsed.clamp(min_centi as f64 / 100.0, max_centi as f64 / 100.0)
                    * 100.0)
                    .round()
                    / 100.0;
                Value::from(value)
            }
            _ => return,
        };
        self.set_field_value(key, value, cx);
    }

    pub(crate) fn cancel_number_input(&mut self, cx: &mut Context<Self>) {
        if self.number_input_key.is_none() {
            return;
        }
        self.number_input = None;
        self.number_input_key = None;
        self._number_input_subscription = None;
        cx.notify();
    }

    /// The colour-picker entity of `json_path`, created on first use and kept
    /// in sync with the stored string (a Reset or file edit moves it).
    pub(crate) fn theme_color_picker(
        &mut self,
        json_path: &'static str,
        stored: &str,
        cx: &mut Context<Self>,
    ) -> Entity<ColorPicker> {
        let choice = if stored == PaneHighlightColor::THEME {
            Some(ColorChoice::Theme)
        } else {
            labonair_theme::parse_color(stored)
                .ok()
                .map(ColorChoice::Color)
        };
        if let Some(picker) = self.color_pickers.get(json_path).cloned() {
            picker.update(cx, |picker, cx| picker.set_value(choice, cx));
            return picker;
        }
        let picker = cx.new(|cx| ColorPicker::new(choice, cx).follow_theme_option());
        let subscription = cx.subscribe(&picker, move |this, _, event: &ColorPickerEvent, cx| {
            let ColorPickerEvent::Change(choice) = event;
            let stored = match choice {
                ColorChoice::Theme => PaneHighlightColor::THEME.to_string(),
                ColorChoice::Color(color) => labonair_theme::to_hex(*color),
            };
            this.set_field_value(json_path, Value::String(stored), cx);
        });
        self._color_subscriptions.push(subscription);
        self.color_pickers.insert(json_path, picker.clone());
        picker
    }
}
