// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pull, push, fetch and in-progress operation continue / abort.

use crate::command_provider;
use crate::GitPanelView;
use gpui::Context;
use serde_json::Value;

impl GitPanelView {
    pub(crate) fn dispatch_pull(&mut self, cx: &mut Context<Self>) {
        self.dispatch_git_command(command_provider::PULL, Value::Null, cx);
    }

    pub(crate) fn dispatch_push(&mut self, cx: &mut Context<Self>) {
        self.dispatch_git_command(command_provider::PUSH, Value::Null, cx);
    }

    /// Force-push through the command's shared confirmation flow.
    pub(crate) fn dispatch_force_push(&mut self, cx: &mut Context<Self>) {
        self.dispatch_git_command(
            command_provider::PUSH,
            serde_json::json!({"forcePush": true}),
            cx,
        );
    }

    pub(crate) fn dispatch_fetch(&mut self, cx: &mut Context<Self>) {
        self.dispatch_git_command(command_provider::FETCH, Value::Null, cx);
    }

    pub(crate) fn abort(&mut self, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.run_op(
            "Abort failed",
            async move { git.abort(root, sid).await },
            cx,
        );
    }

    pub(crate) fn git_continue(&mut self, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.run_op(
            "Continue failed",
            async move { git.continue_operation(root, sid).await },
            cx,
        );
    }

    pub(crate) fn current_branch_has_upstream(&self) -> bool {
        let Some(state) = &self.state else {
            return false;
        };
        state
            .branches
            .iter()
            .any(|b| b.name == state.current_branch && !b.is_remote && b.upstream.is_some())
    }
}
