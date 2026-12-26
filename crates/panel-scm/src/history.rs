// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! History mode: the commit log, its keyboard selection and context menu.

use crate::command_provider;
use crate::history_row::{history_row, is_unpushed, HistoryRowState};
use crate::operations::notify_git_err;
use crate::GitPanelView;
use gpui::{
    div, px, uniform_list, App, ClipboardItem, Context, IntoElement, ParentElement, SharedString,
    Styled,
};
use labonair_git::CommitInfo;
use labonair_ui_kit::{context_menu, IconName, MenuItem, Palette};
use serde_json::Value;
use std::sync::Arc;

const HISTORY_PAGE: usize = 100;
const PREFETCH_ROWS: usize = 20;

/// The loaded part of the commit log, shared with the list's render closure
/// without copying it every frame.
#[derive(Default)]
pub(crate) struct CommitLog {
    commits: Arc<Vec<CommitInfo>>,
    exhausted: bool,
}

impl CommitLog {
    pub(crate) fn clear(&mut self) {
        self.commits = Arc::default();
        self.exhausted = false;
    }

    pub(crate) fn len(&self) -> usize {
        self.commits.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    pub(crate) fn get(&self, index: usize) -> Option<&CommitInfo> {
        self.commits.get(index)
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.exhausted
    }

    pub(crate) fn shared(&self) -> Arc<Vec<CommitInfo>> {
        self.commits.clone()
    }

    fn replace(&mut self, page: Vec<CommitInfo>) {
        self.exhausted = page.len() < HISTORY_PAGE;
        self.commits = Arc::new(page);
    }

    fn append(&mut self, page: Vec<CommitInfo>) {
        self.exhausted = page.len() < HISTORY_PAGE;
        Arc::make_mut(&mut self.commits).extend(page);
    }
}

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
        self.fetch_history(0, cx);
    }

    /// Fetch the next page once the viewport nears the end of the loaded log.
    fn load_more_history(&mut self, cx: &mut Context<Self>) {
        if self.history.exhausted() || self.history.is_empty() {
            return;
        }
        self.fetch_history(self.history.len(), cx);
    }

    fn fetch_history(&mut self, skip: usize, cx: &mut Context<Self>) {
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
        let jh = self.tokio.spawn(async move {
            git.log(
                repo_root,
                Some(HISTORY_PAGE as u32),
                false,
                session,
                (skip > 0).then_some(skip),
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.history_loading = false;
                if this.target_gen != generation {
                    return;
                }
                match res {
                    Ok(commits) => {
                        if skip == 0 {
                            this.history.replace(commits);
                        } else if this.history.len() == skip {
                            this.history.append(commits);
                        }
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
        if let (true, Some(err)) = (self.history.is_empty(), &self.history_error) {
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
        let commits = self.history.shared();
        let selected = self.history_selected;
        let unpushed = self
            .state
            .as_ref()
            .map_or(0, |state| state.status.ahead as usize);
        let width = self.width_class;
        let view = cx.entity();
        let can_load_more = !self.history_loading && !self.history.exhausted();
        let list = uniform_list(
            "git-history-list",
            commits.len(),
            move |range, window, cx| {
                if can_load_more && range.end + PREFETCH_ROWS >= commits.len() {
                    let view = view.clone();
                    window.defer(cx, move |_window, cx| {
                        view.update(cx, |this, cx| this.load_more_history(cx));
                    });
                }
                range
                    .map(|i| {
                        history_row(
                            &commits[i],
                            i,
                            HistoryRowState {
                                selected: selected == Some(i),
                                unpushed: is_unpushed(i, unpushed),
                                width,
                            },
                            c,
                            &view,
                        )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(n: usize) -> CommitInfo {
        CommitInfo {
            hash: format!("{n:040}"),
            short_hash: format!("{n:07}"),
            parent_hashes: Vec::new(),
            author_name: "a".into(),
            author_email: "a@x".into(),
            timestamp: 0,
            subject: format!("c{n}"),
            refs: Vec::new(),
            files_changed: 0,
            insertions: 0,
            deletions: 0,
        }
    }

    fn page(from: usize, len: usize) -> Vec<CommitInfo> {
        (from..from + len).map(commit).collect()
    }

    #[test]
    fn rendering_shares_the_log_instead_of_copying_it() {
        let mut log = CommitLog::default();
        log.replace(page(0, HISTORY_PAGE));
        let frame = log.shared();
        assert!(Arc::ptr_eq(&frame, &log.shared()));
        log.append(page(HISTORY_PAGE, 5));
        assert_eq!(
            frame.len(),
            HISTORY_PAGE,
            "a frame in flight keeps its snapshot"
        );
        assert_eq!(log.len(), HISTORY_PAGE + 5);
    }

    #[test]
    fn a_short_page_marks_the_log_exhausted_and_clear_resets_it() {
        let mut log = CommitLog::default();
        log.replace(page(0, HISTORY_PAGE));
        assert!(!log.exhausted());
        log.append(page(HISTORY_PAGE, 3));
        assert!(log.exhausted());
        assert_eq!(
            log.get(HISTORY_PAGE + 2).map(|c| c.subject.as_str()),
            Some("c102")
        );
        log.clear();
        assert!(log.is_empty() && !log.exhausted());
    }
}
