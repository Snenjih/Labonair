// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Repository target tracking and the status poll loop.

use crate::command_provider;
use crate::history::PanelMode;
use crate::GitPanelView;
use gpui::Context;
use labonair_notifications::{notification_center, Notification};
use serde_json::Value;
use std::time::Duration;

/// Local git status poll interval. Remote targets back off (see
/// [`GitPanelView::poll_interval`]).
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(2000);

const REMOTE_POLL_MULTIPLIER: u32 = 3;

impl GitPanelView {
    pub(crate) fn poll_interval(&self) -> Duration {
        if self.session_id.is_some() {
            POLL_INTERVAL * REMOTE_POLL_MULTIPLIER
        } else {
            POLL_INTERVAL
        }
    }

    /// Points the panel at the active local or remote repository target.
    pub fn set_target(
        &mut self,
        root: Option<String>,
        remote: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let host_id = remote.as_ref().map(|(host, _)| host.clone());
        let session_id = remote.map(|(_, session)| session);
        if self.root == root && self.host_id == host_id && self.session_id == session_id {
            return;
        }
        self.root = root;
        self.host_id = host_id;
        self.session_id = session_id;
        self.refresh(cx);
        cx.notify();
    }

    pub(crate) fn dispatch_git_command(
        &self,
        id: labonair_commands::CommandId,
        args: Value,
        cx: &mut Context<Self>,
    ) {
        command_provider::dispatch_panel_command(
            cx,
            id,
            command_provider::user_args(self.host_id.as_deref(), args),
        );
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let target = (
            self.root.clone(),
            self.host_id.clone(),
            self.session_id.clone(),
        );
        if self.last_target.as_ref() != Some(&target) {
            self.last_target = Some(target.clone());
            self.target_gen += 1;
            // Target changed — clear stale selection + history.
            self.selected = None;
            self.history.clear();
            self.history_selected = None;
            self.history_menu = None;
            self.history_error = None;
            self.dir_collapsed.clear();
        }
        let Some(root) = self.root.clone() else {
            self.is_repo = false;
            self.state = None;
            return;
        };
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let generation = self.target_gen;
        let session = self.session_id.clone();
        let git = self.git.clone();

        let jh = self.tokio.spawn(async move {
            let is_repo = git.is_repo(root.clone(), session.clone()).await?;
            if !is_repo {
                return Ok::<_, String>(None);
            }
            let repo_root = git.repo_root(root.clone(), session.clone()).await?;
            let state = git
                .workspace_state(repo_root.clone(), session.clone())
                .await?;
            Ok(Some((repo_root, state)))
        });

        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                if this.target_gen != generation {
                    return;
                }
                match res {
                    Ok(Some((repo_root, state))) => {
                        let root_changed = this.repo_root.as_deref() != Some(repo_root.as_str());
                        this.is_repo = true;
                        this.repo_root = Some(repo_root);
                        this.state = Some(state);
                        this.poll_error = None;
                        if root_changed {
                            this.selected = None;
                            this.history.clear();
                        }
                        // Only (re)load the log when there is nothing to show —
                        // mutations clear `history` so the next poll refetches.
                        // Avoids a `git log` on every 2 s status poll.
                        if this.mode == PanelMode::History && this.history.is_empty() {
                            this.load_history(cx);
                        }
                    }
                    Ok(None) => {
                        this.is_repo = false;
                        this.repo_root = None;
                        this.state = None;
                        this.poll_error = None;
                    }
                    Err(e) => {
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::problem(
                                    &crate::problems::GIT_STATUS_REFRESH_FAILED,
                                    "Could not refresh the repository status.",
                                )
                                .source("source-control")
                                .details(e.clone())
                                .dedupe_key(format!(
                                    "source-control:refresh:{}:{}",
                                    this.repo_root.clone().unwrap_or_default(),
                                    this.session_id.clone().unwrap_or_default()
                                )),
                                cx,
                            );
                        });
                        this.poll_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_soon(&mut self, cx: &mut Context<Self>) {
        // Force a fresh poll on the next tick regardless of the in-flight flag.
        self.refreshing = false;
        self.refresh(cx);
    }
}
