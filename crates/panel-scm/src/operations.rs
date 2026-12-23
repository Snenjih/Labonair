// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Asynchronous Git operation dispatch, staging and discard, and operation notifications.

use crate::change_list::{bucketize, Section};
use crate::command_provider;
use crate::commit_mode::RepoOperation;
use crate::GitPanelView;
use gpui::{App, Context, SharedString};
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_git::{FileStatus, GitService};
use labonair_notifications::{notification_center, Notification};
use std::time::Duration;

pub(crate) fn notify_git_success(
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    open_url: Option<String>,
    cx: &mut App,
) {
    let mut notification = Notification::success(title, body)
        .source("git")
        .toast_for(Duration::from_secs(8));
    if let Some(url) = open_url {
        notification = notification.action_open_url("git.create-pull-request", "Create PR", url);
    }
    notification_center(cx).update(cx, |center, cx| {
        center.push(notification, cx);
    });
}

pub(crate) fn notify_git_err<T>(
    title: impl Into<SharedString>,
    result: Result<T, String>,
    cx: &mut App,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(message) => {
            let title = title.into();
            let dedupe_key = format!("{}:{message}", title);
            notification_center(cx).update(cx, |center, cx| {
                center.push(
                    Notification::problem_titled(
                        &crate::problems::OPERATION_FAILED,
                        title,
                        "Operation failed",
                    )
                    .source("git")
                    .details(message)
                    .dedupe_key(dedupe_key)
                    .toast_for(Duration::from_secs(8)),
                    cx,
                );
            });
            None
        }
    }
}

impl GitPanelView {
    /// Runs `op` on the tokio runtime, notifies any error, then refreshes. The
    /// op is tagged with a [`RepoOperation`] identity so the affected control
    /// can show progress / be disabled without freezing the whole panel.
    fn run_op_kind<F>(
        &mut self,
        kind: RepoOperation,
        title: &'static str,
        op: F,
        cx: &mut Context<Self>,
    ) where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        self.run_op_kind_with_done(
            kind,
            op,
            move |_this, result, cx| {
                notify_git_err(title, result, cx);
            },
            cx,
        );
    }

    fn run_op_kind_with_done<F, T>(
        &mut self,
        kind: RepoOperation,
        op: F,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        if self.op_in_progress {
            return;
        }
        self.op_in_progress = true;
        self.repo_op = kind;
        cx.notify();
        // Local mutations usually finish in milliseconds; only the network
        // commands should show up immediately.
        let show_after = if kind == RepoOperation::Mutating {
            Duration::from_millis(400)
        } else {
            Duration::ZERO
        };
        let activity = kind.activity_message().and_then(|message| {
            let center = try_activity_center(cx)?;
            let draft =
                ActivityDraft::new(ActivityKind::Git, "git", message).show_after(show_after);
            Some((
                center.clone(),
                center.update(cx, |center, cx| center.begin(draft, cx)),
            ))
        });
        let jh = self.tokio.spawn(op);
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            if let Some((center, id)) = activity {
                center.update(cx, |center, cx| center.finish(id, cx)).ok();
            }
            let _ = this.update(cx, |this, cx| {
                this.op_in_progress = false;
                this.repo_op = RepoOperation::Idle;
                // A mutation may have changed HEAD — drop the cached log so the
                // History tab refetches on its next poll.
                this.history.clear();
                this.refresh_soon(cx);
                done(this, res, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// [`run_op_kind`] with the generic `Mutating` identity.
    pub(crate) fn run_op<F>(&mut self, title: &'static str, op: F, cx: &mut Context<Self>)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        self.run_op_kind(RepoOperation::Mutating, title, op, cx);
    }

    /// Stage every path in `paths` in one sequential op (section / directory
    /// aggregate checkbox).
    pub(crate) fn dispatch_stage_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::STAGE,
            serde_json::json!({"paths": paths}),
            cx,
        );
    }

    /// Unstage every path in `paths` in one sequential op.
    pub(crate) fn dispatch_unstage_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::UNSTAGE,
            serde_json::json!({"paths": paths}),
            cx,
        );
    }

    /// Toggle a whole section's staging (header checkbox).
    pub(crate) fn stage_section(
        &mut self,
        section: Section,
        want_staged: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.state else {
            return;
        };
        let b = bucketize(&state.status);
        let files: &[FileStatus] = match section {
            Section::Conflicts => &b.conflicted,
            Section::Staged => &b.staged,
            Section::Unstaged => &b.unstaged,
            Section::Untracked => &b.untracked,
        };
        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        // The checkbox already reports the desired next state: `true` for the
        // Unstaged / Untracked / Conflicts sections, `false` for the Staged
        // section (whose box is "on").
        if want_staged {
            self.dispatch_stage_paths(paths, cx);
        } else {
            self.dispatch_unstage_paths(paths, cx);
        }
    }

    pub(crate) fn ctx(&self) -> Option<(String, Option<String>, std::sync::Arc<dyn GitService>)> {
        Some((
            self.repo_root.clone()?,
            self.session_id.clone(),
            self.git.clone(),
        ))
    }

    pub(crate) fn dispatch_discard(&mut self, path: String, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::DISCARD,
            serde_json::json!({"paths": [path]}),
            cx,
        );
    }

    /// Like [`run_op`], but hands the raw `Result` to `done` instead of always
    /// notifying — lets callers surface follow-up state.
    pub(crate) fn dispatch<F>(
        &mut self,
        op: F,
        done: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        if self.op_in_progress {
            return;
        }
        self.op_in_progress = true;
        cx.notify();
        let jh = self.tokio.spawn(op);
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.op_in_progress = false;
                done(this, res, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
