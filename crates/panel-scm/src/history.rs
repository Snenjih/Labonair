// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! History mode: the commit log, its keyboard selection and context menu.

use crate::command_provider;
use crate::git_text::short_relative;
use crate::operations::notify_git_err;
use crate::GitPanelView;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, uniform_list, App, ClickEvent, ClipboardItem, Context, InteractiveElement,
    IntoElement, MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled,
};
use labonair_ui_kit::{context_menu, IconName, MenuItem, Palette};
use serde_json::Value;

/// Top-level panel information mode. These are two real modes; a commit log
/// is not a decoration.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum PanelMode {
    #[default]
    Changes,
    History,
}

impl GitPanelView {
    pub(crate) fn set_mode(&mut self, mode: PanelMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.history_menu = None;
        if mode == PanelMode::History && self.history.is_empty() {
            self.load_history(cx);
        }
        cx.notify();
    }

    pub(crate) fn load_history(&mut self, cx: &mut Context<Self>) {
        let Some(repo_root) = self.repo_root.clone() else {
            return;
        };
        if self.history_loading {
            return;
        }
        self.history_loading = true;
        self.history_error = None;
        let session = self.session_id.clone();
        let git = self.git.clone();
        let generation = self.target_gen;
        let jh = self
            .tokio
            .spawn(async move { git.log(repo_root, Some(100), false, session, None).await });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.history_loading = false;
                if this.target_gen != generation {
                    return;
                }
                match res {
                    Ok(commits) => {
                        this.history = commits;
                        this.history_error = None;
                        let stale = this
                            .history_selected
                            .is_none_or(|i| i >= this.history.len());
                        if stale {
                            this.history_selected = (!this.history.is_empty()).then_some(0);
                        }
                    }
                    Err(e) => {
                        this.history_error = Some(e.clone());
                        notify_git_err::<()>("Load history failed", Err(e), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the workspace Diff tab (read-only) for history row `idx`.
    pub(crate) fn open_history_commit(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(repo_root) = self.repo_root.clone() else {
            return;
        };
        let Some(cm) = self.history.get(idx) else {
            return;
        };
        self.history_selected = Some(idx);
        let mut args = serde_json::json!({"hash": cm.hash, "repo": repo_root});
        if let Some(host) = &self.host_id {
            args["host"] = serde_json::json!(host);
        }
        labonair_commands::dispatch_user(
            cx,
            labonair_git::command_provider::OPEN_COMMIT_DIFF,
            args,
        );
        cx.notify();
    }

    /// Move the history keyboard selection by `delta`, clamped.
    pub(crate) fn history_nav(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let last = self.history.len() as isize - 1;
        let cur = self.history_selected.unwrap_or(0) as isize;
        self.history_selected = Some((cur + delta).clamp(0, last) as usize);
        cx.notify();
    }

    pub(crate) fn render_history(&self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        if let Some(err) = &self.history_error {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .px(px(16.0))
                .text_size(c.text(11.0))
                .text_color(c.error)
                .child(SharedString::from("Could not load history"))
                .child(
                    div()
                        .text_color(c.muted)
                        .child(SharedString::from(err.clone())),
                )
                .into_any_element();
        }
        if self.history.is_empty() {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(c.text(11.0))
                .text_color(c.muted)
                .child(SharedString::from(if self.history_loading {
                    "Loading history\u{2026}"
                } else {
                    "No commits"
                }))
                .into_any_element();
        }
        let commits = self.history.clone();
        let selected = self.history_selected;
        let row_h = px(46.0);
        let view = cx.entity();
        let list =
            uniform_list(
                "git-history-list",
                commits.len(),
                move |range, _win, _cx| {
                    range
                        .map(|i| {
                            let cm = &commits[i];
                            let is_sel = selected == Some(i);
                            let click_v = view.clone();
                            let menu_v = view.clone();
                            // Line 1: ref chips + subject. Line 2: author · age, with
                            // the diff stat and short hash pushed to the right.
                            let mut top = div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(c.text(12.0));
                            for r in cm.refs.iter().take(2) {
                                top = top.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.0))
                                        .rounded_sm()
                                        .bg(c.accent.opacity(0.14))
                                        .text_size(c.text(10.0))
                                        .text_color(c.accent)
                                        .child(SharedString::from(r.clone())),
                                );
                            }
                            top = top.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(c.sidebar_fg)
                                    .when(is_sel, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                    .child(SharedString::from(cm.subject.clone())),
                            );
                            let meta =
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(c.text(10.5))
                                    .text_color(c.muted)
                                    .child(div().min_w_0().truncate().child(SharedString::from(
                                        format!(
                                            "{} \u{b7} {}",
                                            cm.author_name,
                                            short_relative(cm.timestamp)
                                        ),
                                    )))
                                    .child(div().flex_1())
                                    .when(cm.insertions > 0, |d| {
                                        d.child(div().flex_none().text_color(c.success).child(
                                            SharedString::from(format!("+{}", cm.insertions)),
                                        ))
                                    })
                                    .when(cm.deletions > 0, |d| {
                                        d.child(div().flex_none().text_color(c.error).child(
                                            SharedString::from(format!("\u{2212}{}", cm.deletions)),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(c.muted.opacity(0.7))
                                            .child(SharedString::from(cm.short_hash.clone())),
                                    );
                            div()
                                .id(("git-history-row", i))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(2.0))
                                .h(row_h)
                                .px(px(12.0))
                                .cursor_pointer()
                                .when(is_sel, |d| d.bg(c.selected_fill))
                                .when(!is_sel, |d| d.hover(|s| s.bg(c.accent.opacity(0.5))))
                                .child(top)
                                .child(meta)
                                .on_click(move |_: &ClickEvent, _w, cx| {
                                    click_v.update(cx, |this, cx| this.open_history_commit(i, cx));
                                })
                                .on_mouse_down(
                                    gpui::MouseButton::Right,
                                    move |ev: &MouseDownEvent, _w, cx| {
                                        menu_v.update(cx, |this, cx| {
                                            this.history_selected = Some(i);
                                            this.history_menu = Some((i, ev.position));
                                            cx.notify();
                                        });
                                    },
                                )
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                },
            )
            .flex_1();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .child(list)
            .children(self.render_history_menu(c, cx))
            .into_any_element()
    }

    fn render_history_menu(&self, c: Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (idx, pos) = self.history_menu?;
        let cm = self.history.get(idx)?;
        let full = cm.hash.clone();
        let short = cm.short_hash.clone();
        let view = cx.entity();
        let close = {
            let v = view.clone();
            move |cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.history_menu = None;
                    cx.notify();
                });
            }
        };
        let items = vec![
            MenuItem::new("gh-view", "View Changes").on_click({
                let v = view.clone();
                move |_, _w, cx| {
                    v.update(cx, |this, cx| {
                        this.history_menu = None;
                        this.open_history_commit(idx, cx);
                    });
                }
            }),
            MenuItem::separator(),
            MenuItem::new("gh-copy-hash", "Copy Commit Hash")
                .icon(IconName::Copy)
                .on_click({
                    let full = full.clone();
                    let close = close.clone();
                    move |_, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                        close(cx);
                    }
                }),
            MenuItem::new("gh-copy-short", "Copy Short Hash")
                .icon(IconName::Copy)
                .on_click({
                    let short = short.clone();
                    let close = close.clone();
                    move |_, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(short.clone()));
                        close(cx);
                    }
                }),
            MenuItem::separator(),
            MenuItem::new("gh-graph", "Open in Git Graph").on_click({
                let v = view.clone();
                move |_, _w, cx| {
                    v.update(cx, |this, cx| {
                        this.history_menu = None;
                        cx.notify();
                    });
                    command_provider::dispatch_panel_command(
                        cx,
                        labonair_commands::CommandId::new("git::OpenGraph"),
                        Value::Null,
                    );
                }
            }),
        ];
        Some(context_menu(pos, c, move |_w, cx| close(cx), items))
    }
}
