// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stash push, apply, drop and the stash panel.

use crate::branches::picker_empty;
use crate::git_text::{stash_conflict_message, stash_display_message};
use crate::operations::notify_git_err;
use crate::{Field, GitPanelView};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, Context, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
};
use labonair_ui_kit::{
    disclosure, h_stack, icon_button_builder, ButtonSize, IconName, ListItem, Palette,
};

impl GitPanelView {
    pub(crate) fn stash_push(&mut self, cx: &mut Context<Self>) {
        let message = {
            let m = self.stash_msg.trim();
            (!m.is_empty()).then(|| m.to_string())
        };
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move { git.stash_push(root, message, None, sid).await },
            move |this, res, cx| {
                this.stash_form_open = false;
                this.stash_msg.clear();
                this.active_field = None;
                notify_git_err("Stash failed", res, cx);
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    /// `pop == true` → `git stash pop`; otherwise `git stash apply`.
    fn stash_apply(&mut self, hash: String, pop: bool, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move {
                if pop {
                    git.stash_pop(root, hash, sid).await
                } else {
                    git.stash_apply(root, hash, sid).await
                }
            },
            move |this, res, cx| {
                if let Err(e) = res {
                    notify_git_err::<()>(
                        if pop {
                            "Stash pop failed"
                        } else {
                            "Stash apply failed"
                        },
                        Err(stash_conflict_message(&e)),
                        cx,
                    );
                }
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    fn open_stash_diff(&mut self, hash: String, _message: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self.repo_root.clone() else {
            return;
        };
        let mut args = serde_json::json!({"hash": hash, "repo": repo_root});
        if let Some(host) = &self.host_id {
            args["host"] = serde_json::json!(host);
        }
        labonair_commands::dispatch_user(cx, labonair_git::command_provider::OPEN_STASH_DIFF, args);
    }

    fn stash_drop(&mut self, hash: String, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move { git.stash_drop(root, hash, sid).await },
            move |this, res, cx| {
                this.drop_confirm_stash = None;
                notify_git_err("Stash drop failed", res, cx);
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    pub(crate) fn render_stash_panel(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(state) = &self.state else {
            return div().into_any_element();
        };
        let entries = state.stash.clone();
        let mut wrap = div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(c.sidebar_border);

        wrap = wrap.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(22.0))
                .px(px(8.0))
                .child(
                    disclosure(
                        "git-stash-hdr",
                        SharedString::from(format!("STASHES ({})", entries.len())),
                        self.stash_collapsed,
                        c.muted,
                        c.sidebar_fg,
                    )
                    .text_size(c.text(10.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.stash_collapsed = !this.stash_collapsed;
                        cx.notify();
                    })),
                )
                .child(
                    icon_button_builder("git-stash-new", c, IconName::Plus)
                        .size(ButtonSize::IconXs)
                        .render()
                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.stash_form_open = true;
                            this.stash_collapsed = false;
                            this.focus_text_field(Field::StashMsg, w, cx);
                            cx.notify();
                        })),
                ),
        );

        if self.stash_collapsed {
            return wrap.into_any_element();
        }

        if self.stash_form_open {
            wrap = wrap.child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .pb(px(4.0))
                    .child(div().flex_1().child(self.text_field(
                        "git-stash-msg",
                        Field::StashMsg,
                        "Stash message (optional)",
                        c,
                        cx,
                    )))
                    .child(
                        self.tool_btn("git-stash-do", "Stash", c, cx, |this, _w, cx| {
                            this.stash_push(cx)
                        }),
                    )
                    .child(
                        self.tool_btn("git-stash-cancel", "Cancel", c, cx, |this, _w, cx| {
                            this.stash_form_open = false;
                            this.stash_msg.clear();
                            this.active_field = None;
                            cx.notify();
                        }),
                    ),
            );
        }

        if entries.is_empty() {
            return wrap.child(picker_empty("No stashes", c)).into_any_element();
        }

        if let Some((idx, _)) = self.drop_confirm_stash.clone() {
            wrap = wrap.child(self.confirm_bar(
                format!("Drop stash@{{{idx}}}?"),
                c,
                vec![
                    ("sdrop-yes", "Drop", c.error),
                    ("sdrop-no", "Cancel", c.muted),
                ],
                cx,
                move |this, id, cx| {
                    if id == "sdrop-yes" {
                        if let Some((_, hash)) = this.drop_confirm_stash.clone() {
                            this.stash_drop(hash, cx);
                        }
                    } else {
                        this.drop_confirm_stash = None;
                        cx.notify();
                    }
                },
            ));
        }

        for e in &entries {
            let diff_hash = e.hash.clone();
            let diff_message = e.message.clone();
            let apply_hash = e.hash.clone();
            let pop_hash = e.hash.clone();
            let drop_idx = e.index;
            let drop_hash = e.hash.clone();
            let trailing = h_stack()
                .gap(px(4.0))
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-stash-diff-{}", e.index)),
                        c,
                        IconName::Diff,
                    )
                    .size(ButtonSize::IconXs)
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.open_stash_diff(diff_hash.clone(), diff_message.clone(), cx);
                        },
                    )),
                )
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-stash-apply-{}", e.index)),
                        c,
                        IconName::Check,
                    )
                    .size(ButtonSize::IconXs)
                    .tooltip("Apply")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.stash_apply(apply_hash.clone(), false, cx);
                        },
                    )),
                )
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-stash-pop-{}", e.index)),
                        c,
                        IconName::ArrowUp,
                    )
                    .size(ButtonSize::IconXs)
                    .tooltip("Pop")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.stash_apply(pop_hash.clone(), true, cx);
                        },
                    )),
                )
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-stash-drop-{}", e.index)),
                        c,
                        IconName::Close,
                    )
                    .size(ButtonSize::IconXs)
                    .icon_color(c.error)
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.drop_confirm_stash = Some((drop_idx, drop_hash.clone()));
                            cx.notify();
                        },
                    )),
                );
            wrap = wrap.child(
                ListItem::new(SharedString::from(format!("git-stash-{}", e.index)), c)
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(c.text(9.0))
                            .text_color(c.muted)
                            .child(SharedString::from(e.index.to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(stash_display_message(&e.message))),
                    )
                    .when(!e.branch.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(c.text(9.0))
                                .text_color(c.muted)
                                .child(SharedString::from(e.branch.clone())),
                        )
                    })
                    .trailing(trailing)
                    .extra(move |row| row.h(px(20.0)).text_size(c.text(11.0))),
            );
        }

        wrap.into_any_element()
    }
}
