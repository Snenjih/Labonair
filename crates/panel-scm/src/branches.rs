// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Branch picker, new-branch form and branch operations.

use crate::command_provider;
use crate::footer::section_label;
use crate::git_text::{filter_branches, resolve_default_from_ref};
use crate::operations::notify_git_err;
use crate::{Field, GitPanelView};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
};
use labonair_git::Branch;
use labonair_ui_kit::{
    checkbox, disclosure, h_stack, icon_button_builder, ButtonSize, IconName, ListItem, Palette,
};

pub(crate) fn picker_empty(text: &'static str, c: Palette) -> impl IntoElement {
    div()
        .px(px(12.0))
        .py(px(4.0))
        .text_size(c.text(11.0))
        .text_color(c.muted)
        .child(SharedString::from(text))
}

impl GitPanelView {
    /// `(name, is_current, is_remote)` for every branch — for the command
    /// palette's `Git: Switch Branch…` sub-page.
    pub fn branch_choices(&self) -> Vec<(String, bool, bool)> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        state
            .branches
            .iter()
            .map(|b| (b.name.clone(), b.name == state.current_branch, b.is_remote))
            .collect()
    }

    fn dispatch_checkout_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::SWITCH_BRANCH,
            serde_json::json!({"name": name}),
            cx,
        );
    }

    pub(crate) fn dispatch_create_branch(&mut self, cx: &mut Context<Self>) {
        let name = self.new_branch_name.trim().to_string();
        if name.is_empty() {
            self.new_branch_error = Some("Branch name is required.".to_string());
            cx.notify();
            return;
        }
        let from = {
            let f = self.new_branch_from.trim();
            if f.is_empty() {
                None
            } else {
                Some(f.to_string())
            }
        };
        self.new_branch_error = None;
        self.dispatch_git_command(
            command_provider::CREATE_BRANCH,
            serde_json::json!({
                "name": name,
                "from": from,
                "checkout": self.new_branch_checkout}),
            cx,
        );
    }

    fn dispatch_delete_branch(&mut self, name: String, force: bool, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::DELETE_BRANCH,
            serde_json::json!({"name": name, "forceDelete": force}),
            cx,
        );
    }

    pub(crate) fn rename_branch(&mut self, cx: &mut Context<Self>) {
        let Some(old) = self.rename_target.clone() else {
            return;
        };
        let new_name = self.rename_buf.trim().to_string();
        if new_name.is_empty() || new_name == old {
            self.rename_target = None;
            self.active_field = None;
            cx.notify();
            return;
        }
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move { git.rename_branch(root, old, new_name, sid).await },
            move |this, res, cx| {
                this.rename_target = None;
                this.active_field = None;
                notify_git_err("Rename branch failed", res, cx);
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    fn open_branch_diff(&mut self, base: String, head: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self.repo_root.clone() else {
            return;
        };
        let mut args = serde_json::json!({"base": base, "head": head, "repo": repo_root});
        if let Some(host) = &self.host_id {
            args["host"] = serde_json::json!(host);
        }
        labonair_commands::dispatch_user(
            cx,
            labonair_git::command_provider::OPEN_BRANCH_DIFF,
            args,
        );
    }

    pub(crate) fn render_branch_picker(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !self.branch_picker_open {
            return div().into_any_element();
        }
        let Some(state) = &self.state else {
            return div().into_any_element();
        };
        let current = state.current_branch.clone();
        let locals = filter_branches(&state.branches, &self.branch_filter, false);
        let remotes = filter_branches(&state.branches, &self.branch_filter, true);
        let filtering = !self.branch_filter.trim().is_empty();

        let mut body = div()
            .id("git-branch-picker")
            .flex()
            .flex_col()
            .max_h(px(320.0))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(c.sidebar_border)
            .bg(c.card);

        // Filter + New Branch.
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(6.0))
                .border_b_1()
                .border_color(c.sidebar_border)
                .child(self.text_field(
                    "git-branch-filter",
                    Field::BranchFilter,
                    "Filter branches\u{2026}",
                    c,
                    cx,
                ))
                .child(self.tool_btn(
                    "git-new-branch-toggle",
                    "+ New Branch\u{2026}",
                    c,
                    cx,
                    |this, w, cx| {
                        this.new_branch_open = !this.new_branch_open;
                        if this.new_branch_open {
                            this.new_branch_from = resolve_default_from_ref(
                                &this
                                    .state
                                    .as_ref()
                                    .map(|s| s.current_branch.clone())
                                    .unwrap_or_default(),
                            );
                            this.focus_text_field(Field::NewBranchName, w, cx);
                        }
                        cx.notify();
                    },
                )),
        );

        if self.new_branch_open {
            body = body.child(self.render_new_branch_form(c, cx));
        }

        // Local branches.
        body = body.child(section_label("Local Branches", c));
        if locals.is_empty() {
            body = body.child(picker_empty(
                if filtering {
                    "No matching branches"
                } else {
                    "No local branches"
                },
                c,
            ));
        } else {
            for b in &locals {
                body = body.child(self.render_branch_row(b, &current, c, cx));
            }
        }

        // Remote branches.
        if !remotes.is_empty() {
            let expanded = filtering || !self.remotes_collapsed;
            body = body.child(
                div()
                    .h(px(22.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(c.sidebar_border)
                    .child(
                        disclosure(
                            "git-remotes-hdr",
                            SharedString::from(format!("REMOTE ({})", remotes.len())),
                            !expanded,
                            c.muted,
                            c.sidebar_fg,
                        )
                        .text_size(c.text(10.0))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _w, cx| {
                                this.remotes_collapsed = !this.remotes_collapsed;
                                cx.notify();
                            },
                        )),
                    ),
            );
            if expanded {
                for b in &remotes {
                    body = body.child(self.render_branch_row(b, &current, c, cx));
                }
            }
        }

        // Tags.
        body = body.child(self.render_tag_section(c, cx));

        body.into_any_element()
    }

    fn render_new_branch_form(&self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .m(px(6.0))
            .p(px(6.0))
            .rounded_sm()
            .border_1()
            .border_color(c.sidebar_border)
            .bg(c.sidebar)
            .child(self.text_field(
                "git-nb-name",
                Field::NewBranchName,
                "Branch name (required)",
                c,
                cx,
            ))
            .child(self.text_field(
                "git-nb-from",
                Field::NewBranchFrom,
                "From (default HEAD)",
                c,
                cx,
            ))
            .child(
                checkbox("git-nb-checkout", c, self.new_branch_checkout)
                    .label("Checkout after create")
                    .on_click(cx.listener(|this, _: &bool, _w, cx| {
                        this.new_branch_checkout = !this.new_branch_checkout;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(
                        self.tool_btn("git-nb-create", "Create", c, cx, |this, _w, cx| {
                            this.dispatch_create_branch(cx)
                        }),
                    )
                    .child(
                        self.tool_btn("git-nb-cancel", "Cancel", c, cx, |this, _w, cx| {
                            this.new_branch_open = false;
                            this.new_branch_error = None;
                            this.active_field = None;
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_branch_row(
        &self,
        b: &Branch,
        current: &str,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let is_current = !b.is_remote && b.name == current;
        let name = b.name.clone();

        if self.rename_target.as_deref() == Some(name.as_str()) {
            return div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .py(px(3.0))
                .child(div().flex_1().child(self.text_field(
                    "git-rename",
                    Field::Rename,
                    "New name",
                    c,
                    cx,
                )))
                .child(
                    self.tool_btn("git-rename-ok", "Rename", c, cx, |this, _w, cx| {
                        this.rename_branch(cx)
                    }),
                )
                .child(
                    self.tool_btn("git-rename-x", "Cancel", c, cx, |this, _w, cx| {
                        this.rename_target = None;
                        this.active_field = None;
                        cx.notify();
                    }),
                )
                .into_any_element();
        }

        let meta = [b.author.clone(), b.committed_relative.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{2022} ");
        let co_name = name.clone();
        let rn_name = name.clone();
        let delete_name = name.clone();
        let compare_base = resolve_default_from_ref(current);
        let compare_head = name.clone();

        let mut trailing = h_stack().gap(px(4.0));
        if !is_current {
            trailing = trailing.child(
                icon_button_builder(
                    SharedString::from(format!("git-branch-diff-{}", name)),
                    c,
                    IconName::Diff,
                )
                .size(ButtonSize::IconXs)
                .tooltip("Compare with current")
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    cx.stop_propagation();
                    this.open_branch_diff(compare_base.clone(), compare_head.clone(), cx);
                })),
            );
        }
        if !b.is_remote {
            trailing = trailing.child(
                icon_button_builder(
                    SharedString::from(format!("git-branch-rn-{}", name)),
                    c,
                    IconName::Pencil,
                )
                .size(ButtonSize::IconXs)
                .tooltip("Rename")
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    this.rename_target = Some(rn_name.clone());
                    this.rename_buf = rn_name.clone();
                    this.focus_text_field(Field::Rename, w, cx);
                    cx.notify();
                })),
            );
            if !is_current {
                trailing = trailing.child(
                    icon_button_builder(
                        SharedString::from(format!("git-branch-del-{}", name)),
                        c,
                        IconName::Close,
                    )
                    .size(ButtonSize::IconXs)
                    .icon_color(c.error)
                    .tooltip("Delete branch")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            cx.stop_propagation();
                            this.dispatch_delete_branch(delete_name.clone(), false, cx);
                        },
                    )),
                );
            }
        }

        let on_click = cx.listener(move |this, _: &ClickEvent, _w, cx| {
            if !is_current {
                this.dispatch_checkout_branch(co_name.clone(), cx);
            }
        });

        ListItem::new(SharedString::from(format!("git-branch-{}", name)), c)
            .child(
                div()
                    .w(px(10.0))
                    .flex_shrink_0()
                    .text_color(c.success)
                    .text_size(c.text(10.0))
                    .child(SharedString::from(if is_current { "\u{2713}" } else { "" })),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .whitespace_nowrap()
                            .child(SharedString::from(name.clone()))
                            .when(b.ahead > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(c.text(9.0))
                                        .text_color(c.success)
                                        .child(SharedString::from(format!("\u{2191}{}", b.ahead))),
                                )
                            })
                            .when(b.behind > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(c.text(9.0))
                                        .text_color(c.error)
                                        .child(SharedString::from(format!("\u{2193}{}", b.behind))),
                                )
                            }),
                    )
                    .when(!meta.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(c.text(10.0))
                                .text_color(c.muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(SharedString::from(meta.clone())),
                        )
                    }),
            )
            .trailing(trailing)
            .extra(move |mut row| {
                row = row.px(px(8.0)).py(px(3.0)).text_size(c.text(12.0));
                if is_current {
                    row = row.bg(c.accent);
                }
                row.on_click(on_click)
            })
            .into_any_element()
    }
}
