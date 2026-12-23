// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Commit composer, adaptive commit mode and the commit action.

use crate::change_list::bucketize;
use crate::command_provider;
use crate::commit_mode::{derive_commit_mode, derive_disabled_reason, CommitMode, DisabledReason};
use crate::{GitPanelView, PanelMenu};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, AppContext, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
};
use labonair_ui_kit::{
    button_disabled, checkbox, icon_button_builder, text_area_surface, text_input, ButtonSize,
    ButtonVariant, IconName, InputEvent, InputState, Palette, TextFieldState,
};

impl GitPanelView {
    /// Aggregate staging counts + whether tracked files are dirty. Drives the
    /// adaptive commit mode / disabled reason.
    fn commit_state(&self) -> (usize, bool, bool) {
        let Some(s) = &self.state else {
            return (0, false, false);
        };
        let b = bucketize(&s.status);
        let staged = b.staged.len();
        let tracked_dirty = !b.unstaged.is_empty();
        let has_conflicts = !b.conflicted.is_empty();
        (staged, tracked_dirty, has_conflicts)
    }

    fn commit_mode(&self) -> CommitMode {
        let (staged, tracked_dirty, _) = self.commit_state();
        derive_commit_mode(self.amend, staged, tracked_dirty)
    }

    fn commit_disabled_reason(&self, message_empty: bool) -> Option<DisabledReason> {
        let (staged, tracked_dirty, has_conflicts) = self.commit_state();
        derive_disabled_reason(
            message_empty,
            staged,
            tracked_dirty,
            has_conflicts,
            self.repo_op,
            self.amend,
        )
    }

    fn do_commit(&mut self, msg: String, window: &mut Window, cx: &mut Context<Self>) {
        let msg = msg.trim().to_string();
        if self.commit_disabled_reason(msg.is_empty()).is_some() {
            return;
        }
        let mode = self.commit_mode();
        let amend = matches!(mode, CommitMode::Amend);
        self.commit_error = None;
        self.commit_seed.clear();
        if let Some(input) = self.commit_input.clone() {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.amend = false;
        self.dispatch_git_command(
            command_provider::COMMIT,
            serde_json::json!({"message": msg, "amend": amend}),
            cx,
        );
    }

    /// Create the `InputState` lazily (it needs a `Window`). Mirrors the AI
    /// composer's pattern: an `InputEvent::PressEnter { secondary }` commits on
    /// ⌘↵ / Ctrl↵.
    pub(crate) fn ensure_commit_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit_input.is_some() {
            return;
        }
        let seed = std::mem::take(&mut self.commit_seed);
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .multi_line(true)
                .auto_grow(2, 8)
                .placeholder("Enter commit message");
            if !seed.is_empty() {
                s.set_value(seed, window, cx);
            }
            s
        });
        let view = cx.entity();
        window
            .subscribe(
                &input,
                cx,
                move |input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { secondary } => {
                        if !*secondary {
                            return;
                        }
                        let v = input.read(cx).value().to_string();
                        let trimmed = v.strip_suffix('\n').unwrap_or(&v).to_string();
                        view.update(cx, |this, cx| this.do_commit(trimmed, window, cx));
                    }
                    InputEvent::Focus => {
                        view.update(cx, |this, cx| {
                            this.commit_input_focused = true;
                            cx.notify();
                        });
                    }
                    InputEvent::Blur => {
                        view.update(cx, |this, cx| {
                            this.commit_input_focused = false;
                            cx.notify();
                        });
                    }
                    _ => {}
                },
            )
            .detach();
        self.commit_input = Some(input);
    }

    fn commit_text(&self, cx: &App) -> String {
        match &self.commit_input {
            Some(i) => i.read(cx).value().to_string(),
            None => self.commit_seed.clone(),
        }
    }

    /// Editor-backed commit composer with a flat, editor-like surface and a
    /// compact action rail matching the Source Control reference layout.
    pub(crate) fn render_commit_composer(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let text = self.commit_text(cx);
        let mode = self.commit_mode();
        let disabled = self.commit_disabled_reason(text.trim().is_empty());
        let disabled_desc = disabled.map(|d| d.describe());
        let title_len = text.lines().next().map(|l| l.chars().count()).unwrap_or(0);
        let over_title = title_len > 72;

        let input_el: gpui::AnyElement = match &self.commit_input {
            Some(input) => text_input(input, c).into_any_element(),
            None => div()
                .id("git-commit-input-seed")
                .flex_1()
                .p(px(10.0))
                .text_size(c.text(12.0))
                .text_color(c.muted)
                .child(SharedString::from("Enter commit message"))
                .into_any_element(),
        };

        let commit_label = SharedString::from(mode.label());
        let mut commit_btn = if disabled_desc.is_some() {
            button_disabled("git-commit-btn", c, ButtonVariant::Outlined, ButtonSize::Sm)
        } else {
            labonair_ui_kit::button("git-commit-btn", c, ButtonVariant::Outlined, ButtonSize::Sm)
        }
        .child(commit_label);
        if let Some(desc) = disabled_desc {
            // The shared disabled builder removes focus and pointer affordance.
            let desc = SharedString::from(desc);
            commit_btn = commit_btn
                .tooltip(move |w, cx| labonair_ui_kit::Tooltip::new(desc.clone()).build(w, cx));
        } else {
            commit_btn = commit_btn.on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                let msg = this.commit_text(cx);
                this.do_commit(msg, w, cx);
            }));
        }

        let commit_menu = icon_button_builder("git-commit-menu", c, IconName::ChevronDown)
            .variant(ButtonVariant::Outlined)
            .size(ButtonSize::IconXs)
            .tooltip("Commit options")
            .render()
            .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                this.panel_menu = Some((PanelMenu::Commit, ev.position()));
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.sidebar_border)
            .bg(c.sidebar)
            .min_h(if self.commit_expanded {
                px(220.0)
            } else {
                px(150.0)
            })
            .gap(px(2.0))
            .child(text_area_surface(
                "git-commit-box",
                c,
                if self.commit_input_focused {
                    TextFieldState::Focused
                } else {
                    TextFieldState::Normal
                },
                input_el,
            ))
            .when(over_title, |d| {
                d.child(div().text_size(c.text(10.0)).text_color(c.warning).child(
                    SharedString::from(format!(
                        "Title is {title_len} chars (recommended \u{2264} 72)"
                    )),
                ))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(38.0))
                    .px(px(8.0))
                    .child(
                        checkbox("git-amend", c, self.amend)
                            .label("Amend")
                            .on_click(cx.listener(|this, _: &bool, _w, cx| {
                                this.amend = !this.amend;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        icon_button_builder("git-commit-expand", c, IconName::Maximize)
                            .size(ButtonSize::IconXs)
                            .selected(self.commit_expanded)
                            .tooltip("Expand message")
                            .render()
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.commit_expanded = !this.commit_expanded;
                                cx.notify();
                            })),
                    )
                    .child(commit_btn)
                    .child(commit_menu),
            )
            .into_any_element()
    }
}
