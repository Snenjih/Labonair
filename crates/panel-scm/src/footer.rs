// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Repository status footer and shared panel chrome helpers.

use crate::chrome::action_variant;
use crate::commit_mode::RepoOperation;
use crate::{GitPanelView, PanelMenu};
use gpui::{
    div, px, ClickEvent, Context, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_ui_kit::{icon_button_builder, ButtonSize, ButtonVariant, IconName, Palette};

pub(crate) fn section_label(text: &'static str, c: Palette) -> impl IntoElement {
    div()
        .h(px(20.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .text_size(c.text(10.0))
        .text_color(c.muted)
        .child(SharedString::from(text.to_uppercase()))
}

impl GitPanelView {
    pub(crate) fn tool_btn(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        c: Palette,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        self.tool_btn_as(ButtonVariant::Transparent, id, label, c, cx, on_click)
    }

    pub(crate) fn tool_btn_as(
        &self,
        variant: ButtonVariant,
        id: &'static str,
        label: impl Into<SharedString>,
        c: Palette,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        labonair_ui_kit::button(id, c, variant, ButtonSize::Xs)
            .child(label.into())
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| on_click(this, w, cx)))
    }

    /// Repository status summary with branch, ahead/behind, repository actions,
    /// stashes, tags, and any in-progress Continue / Abort actions.
    pub(crate) fn render_footer(&self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(state) = &self.state else {
            return div().into_any_element();
        };
        let status = &state.status;
        let in_progress =
            status.merge_in_progress || status.rebase_in_progress || status.cherry_pick_in_progress;

        let mut bar = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.sidebar_border);

        let narrow = self.width_class.is_narrow();
        let repo_name = self
            .repo_root
            .as_deref()
            .and_then(|root| root.rsplit('/').find(|part| !part.is_empty()))
            .unwrap_or("Repository");
        let branch_name = if state.current_branch.is_empty() {
            "—"
        } else {
            &state.current_branch
        };
        let branch_label = if narrow {
            branch_name.to_string()
        } else {
            format!("{repo_name} / {branch_name}")
        };
        let branch_button = icon_button_builder("git-branch-toggle", c, IconName::GitBranch)
            .size(ButtonSize::Xs)
            .selected(self.branch_picker_open)
            .tooltip(format!("{repo_name} / {branch_name}"))
            .label(branch_label)
            .render()
            .flex_1()
            .min_w_0()
            .justify_start()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                this.branch_picker_open = !this.branch_picker_open;
                cx.notify();
            }));
        let push_label = if self.current_branch_has_upstream() {
            "Push"
        } else {
            "Publish"
        };
        let push_text = match (narrow, status.ahead) {
            (true, 0) => None,
            (true, ahead) => Some(ahead.to_string()),
            (false, 0) => Some(push_label.to_string()),
            (false, ahead) => Some(format!("{ahead} {push_label}")),
        };
        let push_button = {
            let button = icon_button_builder("git-push", c, IconName::ArrowUp)
                .variant(action_variant(&c))
                .size(ButtonSize::Xs)
                .tooltip(push_label);
            match push_text {
                Some(text) => button.label(text),
                None => button,
            }
            .render()
            .flex_none()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.dispatch_push(cx)))
        };
        let push_menu = icon_button_builder("git-repo-menu", c, IconName::ChevronDown)
            .variant(action_variant(&c))
            .size(ButtonSize::IconXs)
            .tooltip("Repository menu")
            .render()
            .flex_none()
            .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                this.panel_menu = Some((PanelMenu::Repo, ev.position()));
                cx.notify();
            }));

        let mut row = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(36.0))
            .px(px(6.0))
            .text_size(c.text(11.0))
            .child(branch_button);
        if self.repo_op.is_busy() && !narrow {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(c.text(10.0))
                    .text_color(c.muted)
                    .child(SharedString::from(match self.repo_op {
                        RepoOperation::Fetching => "fetching\u{2026}",
                        RepoOperation::Pulling => "pulling\u{2026}",
                        RepoOperation::Pushing => "pushing\u{2026}",
                        _ => "working\u{2026}",
                    })),
            );
        }
        row = row.child(push_button).child(push_menu);
        bar = bar.child(row);

        if in_progress {
            let text = if status.merge_in_progress {
                "Merge in progress \u{2014} resolve conflicts, then commit or Abort"
            } else if status.rebase_in_progress {
                "Rebase in progress \u{2014} resolve conflicts, then Continue or Abort"
            } else {
                "Cherry-pick in progress"
            };
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(c.warning.opacity(0.12))
                    .text_size(c.text(10.0))
                    .text_color(c.warning)
                    .child(SharedString::from(text))
                    .child(
                        self.tool_btn("git-continue", "Continue", c, cx, |this, _w, cx| {
                            this.git_continue(cx)
                        }),
                    )
                    .child(
                        self.tool_btn("git-abort", "Abort", c, cx, |this, _w, cx| this.abort(cx)),
                    ),
            );
        }

        bar.into_any_element()
    }

    pub(crate) fn confirm_bar(
        &self,
        text: String,
        c: Palette,
        actions: Vec<(&'static str, &'static str, gpui::Hsla)>,
        cx: &mut Context<Self>,
        on_action: impl Fn(&mut Self, &'static str, &mut Context<Self>) + 'static + Clone,
    ) -> gpui::AnyElement {
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(c.warning.opacity(0.10))
            .text_size(c.text(10.0))
            .text_color(c.warning)
            .child(div().flex_1().child(SharedString::from(text)));
        for (id, label, color) in actions {
            let cb = on_action.clone();
            row = row.child(
                labonair_ui_kit::button(
                    id,
                    c,
                    if color == c.error {
                        ButtonVariant::TintedError
                    } else {
                        action_variant(&c)
                    },
                    ButtonSize::Xs,
                )
                .child(SharedString::from(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.stop_propagation();
                    cb(this, id, cx);
                })),
            );
        }
        row.into_any_element()
    }

    pub(crate) fn render_no_repo(&self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .flex_1()
            .gap(px(8.0))
            .p(px(12.0))
            .text_center()
            .text_size(c.text(11.0))
            .text_color(c.muted)
            .child("No Git repository at the current folder")
            .child(
                self.tool_btn("git-retry", "Refresh", c, cx, |this, _w, cx| {
                    this.refresh_soon(cx)
                }),
            )
            .into_any_element()
    }
}
