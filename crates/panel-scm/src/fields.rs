// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Native text fields behind the branch, tag and stash forms.

use crate::history::PanelMode;
use crate::{Field, GitPanelView};
use gpui::{div, AppContext, Context, IntoElement, KeyDownEvent, Window};
use labonair_ui_kit::{
    text_field, text_field_surface_sized, text_input, InputEvent, Palette, TextFieldSize,
    TextFieldState,
};

impl GitPanelView {
    pub(crate) fn ensure_field_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const FIELDS: &[(Field, &str)] = &[
            (Field::BranchFilter, "Filter branches…"),
            (Field::NewBranchName, "Branch name"),
            (Field::NewBranchFrom, "Create from (branch or commit)"),
            (Field::TagName, "Tag name"),
            (Field::TagMessage, "Message (optional)"),
            (Field::TagFrom, "Create from (branch or commit)"),
            (Field::StashMsg, "Stash message (optional)"),
            (Field::Rename, "New name"),
        ];

        for (field, placeholder) in FIELDS {
            let value = self.field_value(*field).to_string();
            if let Some(input) = self.field_inputs.get(field).cloned() {
                if input.read(cx).value().as_ref() != value.as_str() {
                    input.update(cx, |state, cx| state.set_value(value, window, cx));
                }
                continue;
            }

            let input = cx.new(|cx| {
                let mut state = text_field(window, cx).placeholder(*placeholder);
                if !value.is_empty() {
                    state.set_value(value, window, cx);
                }
                state
            });
            let subscription =
                cx.subscribe(
                    &input,
                    move |this, input, event: &InputEvent, cx| match event {
                        InputEvent::Change => {
                            let value = input.read(cx).value().to_string();
                            *this.field_buf_mut(*field) = value;
                            cx.notify();
                        }
                        InputEvent::Focus => {
                            this.active_field = Some(*field);
                            cx.notify();
                        }
                        InputEvent::Blur => {
                            if this.active_field == Some(*field) {
                                this.active_field = None;
                                cx.notify();
                            }
                        }
                        InputEvent::PressEnter { .. } => {}
                    },
                );
            self.field_inputs.insert(*field, input);
            self._field_input_subscriptions.push(subscription);
        }
    }

    pub(crate) fn focus_text_field(
        &mut self,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_field = Some(field);
        if let Some(input) = self.field_inputs.get(&field).cloned() {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    fn field_buf_mut(&mut self, f: Field) -> &mut String {
        match f {
            Field::BranchFilter => &mut self.branch_filter,
            Field::NewBranchName => &mut self.new_branch_name,
            Field::NewBranchFrom => &mut self.new_branch_from,
            Field::TagName => &mut self.new_tag_name,
            Field::TagMessage => &mut self.new_tag_message,
            Field::TagFrom => &mut self.new_tag_from,
            Field::StashMsg => &mut self.stash_msg,
            Field::Rename => &mut self.rename_buf,
        }
    }

    fn field_value(&self, f: Field) -> &str {
        match f {
            Field::BranchFilter => &self.branch_filter,
            Field::NewBranchName => &self.new_branch_name,
            Field::NewBranchFrom => &self.new_branch_from,
            Field::TagName => &self.new_tag_name,
            Field::TagMessage => &self.new_tag_message,
            Field::TagFrom => &self.new_tag_from,
            Field::StashMsg => &self.stash_msg,
            Field::Rename => &self.rename_buf,
        }
    }

    fn submit_field(&mut self, f: Field, cx: &mut Context<Self>) {
        match f {
            Field::BranchFilter => {}
            Field::NewBranchName | Field::NewBranchFrom => self.dispatch_create_branch(cx),
            Field::TagName | Field::TagMessage | Field::TagFrom => self.create_tag(cx),
            Field::StashMsg => self.stash_push(cx),
            Field::Rename => self.rename_branch(cx),
        }
    }

    fn cancel_field(&mut self, f: Field) {
        match f {
            Field::BranchFilter => self.branch_filter.clear(),
            Field::NewBranchName | Field::NewBranchFrom => {
                self.new_branch_open = false;
                self.new_branch_error = None;
            }
            Field::TagName | Field::TagMessage | Field::TagFrom => {
                self.new_tag_open = false;
                self.tag_error = None;
            }
            Field::StashMsg => {
                self.stash_form_open = false;
                self.stash_msg.clear();
            }
            Field::Rename => self.rename_target = None,
        }
        self.active_field = None;
    }

    pub(crate) fn on_field_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field else {
            // No text field focused — drive History-tab list navigation.
            if self.mode == PanelMode::History && self.history_menu.is_none() {
                match ev.keystroke.key.as_str() {
                    "down" | "j" => {
                        self.history_nav(1, cx);
                        cx.stop_propagation();
                    }
                    "up" | "k" => {
                        self.history_nav(-1, cx);
                        cx.stop_propagation();
                    }
                    "enter" => {
                        if let Some(i) = self.history_selected {
                            self.open_history_commit(i, cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }
            return;
        };
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => {
                self.cancel_field(field);
                window.focus(&self.focus);
            }
            "enter" => self.submit_field(field, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The UI kit owns the shared field surface and native editor behavior.
    pub(crate) fn text_field(
        &self,
        id: &'static str,
        field: Field,
        _placeholder: &'static str,
        c: Palette,
        _cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let active = self.active_field == Some(field);
        let Some(input) = self.field_inputs.get(&field) else {
            return div().into_any_element();
        };
        text_field_surface_sized(
            id,
            c,
            if active {
                TextFieldState::Focused
            } else {
                TextFieldState::Normal
            },
            TextFieldSize::Compact,
            text_input(input, c),
        )
        .into_any_element()
    }
}
