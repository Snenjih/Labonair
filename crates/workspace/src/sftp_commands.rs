// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace adapter for SFTP pane command targeting.

use gpui::{App, Entity, Task};
use labonair_commands_core::{CommandError, CommandResult};
use labonair_sftp_ui::command_provider::SftpCommandHost;
use labonair_sftp_ui::SftpView;

use crate::Workspace;

pub(crate) struct WorkspaceSftpCommandHost(Entity<Workspace>);

impl WorkspaceSftpCommandHost {
    pub(crate) fn new(workspace: Entity<Workspace>) -> Self {
        Self(workspace)
    }
}

impl SftpCommandHost for WorkspaceSftpCommandHost {
    fn view_for_pane(&self, pane_id: &str, cx: &mut App) -> Result<Entity<SftpView>, CommandError> {
        self.0.update(cx, |workspace, _| {
            workspace.sftp_view_for_public_id(pane_id)
        })
    }

    fn open_remote_file(&self, pane_id: &str, path: String, cx: &mut App) -> Task<CommandResult> {
        self.0.update(cx, |workspace, cx| {
            workspace.open_sftp_remote_file(pane_id, path, cx)
        })
    }
}
