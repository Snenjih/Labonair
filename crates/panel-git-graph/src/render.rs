// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Header, commit rows, detail pane and centre area of the graph view.

use super::*;

impl GitGraphView {
    /// The graph's entries in its pane header.
    pub fn pane_header(&mut self, cx: &mut Context<Self>) -> HeaderContribution {
        let c = self.colors(cx);
        let repo = self.repo_path.clone().unwrap_or_default();
        let name = repo.rsplit('/').next().unwrap_or(&repo).to_string();
        let parent = repo.strip_suffix(&name).unwrap_or("").to_string();
        let remote = self.session_id.is_some();
        let history = self.file_history_path.as_deref().map(|path| {
            let name = Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(path);
            format!("File History · {name}")
        });

        let detail = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .whitespace_nowrap()
            .text_size(c.palette.text(11.0))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(c.palette.muted)
                            .child(SharedString::from(parent)),
                    )
                    .child(
                        div()
                            .text_color(c.palette.fg)
                            .child(SharedString::from(name)),
                    ),
            )
            .when(remote, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(c.palette.border)
                        .px(px(4.0))
                        .text_size(c.palette.text(9.0))
                        .text_color(c.palette.muted)
                        .child(SharedString::from("Remote")),
                )
            })
            .when_some(history, |d, history| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_color(c.palette.accent)
                        .child(SharedString::from(history)),
                )
            });

        let mut header = HeaderContribution {
            detail: Some(detail.into_any_element()),
            items: Vec::new(),
        };
        if let Some(refreshed) = self.last_refreshed {
            let now = labonair_util::time::now_secs();
            let age = labonair_util::time::ago(now - refreshed.elapsed().as_secs() as i64, now);
            header.status(div().text_size(c.palette.text(10.0)).child(age));
        }
        let view = cx.entity();
        header.action(
            HeaderAction::icon("refresh", IconName::RotateCw, "Refresh", move |_, _, cx| {
                view.update(cx, |this, cx| this.reload(cx));
            })
            .disabled(self.loading),
        );
        header
    }

    pub(super) fn render_rows(&self, c: GraphColors, cx: &mut Context<Self>) -> Div {
        let commits = self.commits.clone();
        let selected = self.selected;
        let max_lanes = self.max_lane_count;
        let head = self.head_branch.clone();
        let mono = self.mono(cx);
        let view = cx.entity();

        let list = uniform_list("git-graph-rows", commits.len(), move |range, _win, _cx| {
            let head = head.as_deref();
            range
                .map(|i| {
                    let commit = &commits[i];
                    let v = view.clone();
                    let v2 = view.clone();
                    commit_row(i, c, commit, selected == Some(i), max_lanes, head, &mono)
                        .on_click(move |_e: &ClickEvent, _w, cx| {
                            v.update(cx, |this, cx| this.select(i, cx));
                        })
                        .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _w, cx| {
                            v2.update(cx, |this, cx| {
                                this.select(i, cx);
                                this.commit_menu = Some((i, ev.position));
                                cx.notify();
                            });
                        })
                })
                .collect::<Vec<_>>()
        })
        .flex_1();

        let mut col = div().flex().flex_col().flex_1().min_w_0().child(list);

        if self.has_more {
            col = col.child(
                button(
                    "git-graph-load-more",
                    c.palette,
                    ButtonVariant::Link,
                    ButtonSize::Sm,
                )
                .w_full()
                .justify_center()
                .h(px(30.0))
                .border_t_1()
                .border_color(c.palette.border)
                .text_color(c.palette.muted)
                .child(SharedString::from(if self.loading {
                    "Loading\u{2026}"
                } else {
                    "Load more commits"
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.load_more(cx))),
            );
        }

        col
    }

    pub(super) fn render_detail(&self, c: GraphColors, cx: &mut Context<Self>) -> Div {
        let Some(idx) = self.selected else {
            return div();
        };
        let Some(commit) = self.commits.get(idx).cloned() else {
            return div();
        };
        let info = &commit.info;
        let mono = self.mono(cx);

        let (added, removed): (u32, u32) = self
            .detail_numstat
            .as_ref()
            .map(|files| {
                files
                    .iter()
                    .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed))
            })
            .unwrap_or((0, 0));

        let header = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .p(px(16.0))
            .child(
                div()
                    .w(px(48.0))
                    .h(px(48.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(999.0))
                    .bg(avatar_color(&info.author_name, &c.charts))
                    .text_size(c.palette.text(18.0))
                    .text_color(c.palette.fg)
                    .child(SharedString::from(initials(&info.author_name))),
            )
            .child(
                div()
                    .text_size(c.palette.text(13.0))
                    .text_color(c.palette.fg)
                    .child(SharedString::from(info.author_name.clone())),
            )
            .child(
                div()
                    .text_size(c.palette.text(11.0))
                    .text_color(c.palette.muted)
                    .child(SharedString::from(format_commit_date(info.timestamp))),
            );

        let meta = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(16.0))
            .pb(px(12.0))
            .text_size(c.palette.text(11.0))
            .text_color(c.palette.muted)
            .child(
                div()
                    .truncate()
                    .child(SharedString::from(info.author_email.clone())),
            )
            .child(
                button(
                    "git-graph-copy-hash",
                    c.palette,
                    ButtonVariant::Transparent,
                    ButtonSize::Xxs,
                )
                .font(mono.clone())
                .tooltip(|window, cx| Tooltip::new("Copy hash").build(window, cx))
                .child(SharedString::from(info.hash.clone()))
                .on_click({
                    let h = info.hash.clone();
                    cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.dispatch_copy_hash(h.clone(), cx);
                    })
                }),
            )
            .child(div().truncate().child(SharedString::from(format!(
                "parents: {}",
                if info.parent_hashes.is_empty() {
                    "(root)".to_string()
                } else {
                    info.parent_hashes
                        .iter()
                        .map(|p| p.chars().take(7).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ))));

        let subject = div()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(c.palette.border)
            .text_size(c.palette.text(12.0))
            .text_color(c.palette.fg)
            .child(SharedString::from(info.subject.clone()));

        let files_head = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(8.0))
            .text_size(c.palette.text(11.0))
            .child(
                div()
                    .text_color(c.palette.muted)
                    .child(SharedString::from(format!(
                        "{} changed files",
                        info.files_changed
                    ))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .font(mono.clone())
                    .when(added > 0, |d| {
                        d.child(
                            div()
                                .text_color(c.palette.success)
                                .child(SharedString::from(format!("+{added}"))),
                        )
                    })
                    .when(removed > 0, |d| {
                        d.child(
                            div()
                                .text_color(c.palette.error)
                                .child(SharedString::from(format!("\u{2212}{removed}"))),
                        )
                    }),
            );

        let mut file_list = div().flex().flex_col().px(px(8.0)).pb(px(8.0));
        match &self.detail_numstat {
            None => {
                file_list = file_list.child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(c.palette.text(11.0))
                        .text_color(c.palette.muted)
                        .child(SharedString::from("Loading\u{2026}")),
                );
            }
            Some(files) => {
                for (i, f) in files.iter().enumerate() {
                    let trailing = div()
                        .flex()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .font(mono.clone())
                        .text_size(c.palette.text(9.5))
                        .when(f.added > 0, |d| {
                            d.child(
                                div()
                                    .text_color(c.palette.success)
                                    .child(SharedString::from(format!("+{}", f.added))),
                            )
                        })
                        .when(f.removed > 0, |d| {
                            d.child(
                                div()
                                    .text_color(c.palette.error)
                                    .child(SharedString::from(format!("-{}", f.removed))),
                            )
                        });

                    // Not interactive (no `on_click`) — `.extra` neutralises
                    // the `ListItem` default hover/pointer chrome, matching
                    // `transfers.rs`'s informational-row convention.
                    file_list = file_list.child(
                        ListItem::new(("git-graph-detail-file", i), c.palette)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(f.path.clone())),
                            )
                            .trailing(trailing)
                            .extra(|row| row.cursor_default()),
                    );
                }
            }
        }

        let can_prev = idx + 1 < self.commits.len();
        let can_next = idx > 0;
        let nav = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .p(px(8.0))
            .border_t_1()
            .border_color(c.palette.border)
            .child(nav_btn(
                "git-graph-prev",
                "\u{2191} Older",
                can_prev,
                c,
                cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if idx + 1 < this.commits.len() {
                        this.select(idx + 1, cx);
                    }
                }),
            ))
            .child(
                button(
                    "git-graph-view-changes",
                    c.palette,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child(SharedString::from("View Changes"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if let Some(hash) = this.commit_hash(idx) {
                        this.dispatch_repo_command(
                            command_provider::OPEN_COMMIT_DIFF,
                            json!({"hash": hash}),
                            cx,
                        );
                    }
                })),
            )
            .child(nav_btn(
                "git-graph-next",
                "Newer \u{2193}",
                can_next,
                c,
                cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if this.selected.is_some_and(|s| s > 0) {
                        this.select(idx - 1, cx);
                    }
                }),
            ));

        let body = div()
            .id("git-graph-detail-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(subject)
            .child(
                div()
                    .border_t_1()
                    .border_color(c.palette.border)
                    .child(files_head),
            )
            .child(file_list);

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(320.0))
            .border_l_1()
            .border_color(c.palette.border)
            .bg(c.palette.bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .h(px(24.0))
                    .px(px(8.0))
                    .child(
                        icon_button_builder("git-graph-detail-close", c.palette, IconName::Close)
                            .size(ButtonSize::IconXs)
                            .tooltip("Close")
                            .render()
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.selected = None;
                                this.detail_numstat = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(header)
            .child(meta)
            .child(body)
            .child(nav)
    }

    pub(super) fn render_center(&self, c: GraphColors, cx: &mut Context<Self>) -> Div {
        match &self.state {
            GraphState::Idle => center_message(
                "No repository",
                "Open a folder containing a Git repository to view the graph.",
                c,
            ),
            GraphState::Loading if self.commits.is_empty() => {
                center_message("Loading commits\u{2026}", "", c)
            }
            GraphState::NoRepo => center_message(
                "No repository",
                "The selected folder is not a Git repository.",
                c,
            ),
            // The detailed failure is retained in Notifications. Keep the
            // graph surface neutral so the same error is not rendered twice.
            GraphState::Error(_) => center_message("Git history unavailable", "", c),
            GraphState::Loading | GraphState::Loaded => {
                if self.commits.is_empty() {
                    if self.file_history_path.is_some() {
                        center_message("No file history found", "No commits changed this file.", c)
                    } else {
                        center_message("No commits found", "", c)
                    }
                } else {
                    self.render_rows(c, cx)
                }
            }
        }
    }
}
