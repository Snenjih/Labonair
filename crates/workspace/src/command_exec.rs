// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::{Context, Window};
use labonair_commands_core::CommandError;
use labonair_hosts::{HostOpenMode, HostOpenRequest};
use serde_json::{json, Value};

use crate::command_args::PaneLaunch;
use crate::pane::PaneId;
use crate::Workspace;

pub(crate) fn space_public(id: labonair_workspace_storage::SpaceId) -> String {
    format!("space:{}", id.as_uuid())
}

pub(crate) fn tab_public(id: labonair_workspace_storage::TabId) -> String {
    format!("tab:{}", id.as_uuid())
}

pub(crate) fn pane_public(id: labonair_workspace_storage::PaneId) -> String {
    format!("pane:{}", id.as_uuid())
}

impl Workspace {
    pub(crate) fn open_host_command(
        &mut self,
        request: HostOpenRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::pane_commands::Created, CommandError> {
        if !self.host_view.host_ids(cx).contains(&request.host_id) {
            return Err(CommandError::no_target("no saved host has this id"));
        }
        match request.mode {
            HostOpenMode::Ssh => {
                let ssh_id = self
                    .connect_host_with(
                        request.host_id.clone(),
                        request.route_override.clone(),
                        window,
                        cx,
                    )
                    .ok_or_else(|| CommandError::failed("the SSH tab could not be opened"))?;
                if let Some(dir) = &request.cwd {
                    self.queue_remote_cd(&ssh_id, dir, cx);
                }
                let (tab, pane) = self
                    .panes
                    .ssh_by_id(&ssh_id)
                    .map(|ssh| (ssh.tab_id, ssh.pane_id))
                    .ok_or_else(|| CommandError::failed("the SSH tab was not created"))?;
                Ok(crate::pane_commands::Created::Ready(
                    self.created(tab, pane, cx),
                ))
            }
            HostOpenMode::Sftp => match self.open_sftp_target(request.host_id, window, cx)? {
                crate::SftpOpen::Ready(tab, pane) => Ok(crate::pane_commands::Created::Ready(
                    self.created(tab, pane, cx),
                )),
                crate::SftpOpen::Pending(tab) => Ok(crate::pane_commands::Created::Pending(
                    self.await_created_tab(tab, cx),
                )),
            },
        }
    }

    /// `pane:<uuid>` of `pane`, minted when its record was created.
    pub(crate) fn public_pane_id(&mut self, pane: PaneId) -> String {
        pane_public(self.panes.record_mut(pane).public_id)
    }

    // ── Pane labels ────────────────────────────────────────────────────

    pub(crate) fn set_pane_label(
        &mut self,
        pane: PaneId,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.panes.record_mut(pane).label = label;
        self.sync_pane_meta(cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    // ── Creating terminals ─────────────────────────────────────────────

    pub(crate) fn created(&mut self, tab: u64, pane: PaneId, cx: &mut Context<Self>) -> Value {
        let ids = self
            .tabs
            .read(cx)
            .get(tab)
            .map(|t| (t.shared_id, t.space_id));
        let Some((tab_id, space)) = ids else {
            return Value::Null;
        };
        let space = self
            .spaces
            .read(cx)
            .get(space)
            .map(|s| space_public(s.shared_id));
        let pane = self.public_pane_id(pane);
        self.save_session_soon(cx);
        json!({
            "space": space.filter(|_| self.shared.phase.is_ready()),
            "tab": tab_public(tab_id),
            "pane": pane,
        })
    }
}

pub(crate) fn check_cwd(launch: &PaneLaunch) -> Result<(), CommandError> {
    match &launch.cwd {
        Some(cwd) if !std::path::Path::new(cwd).is_dir() => Err(CommandError::bad_args(format!(
            "`{cwd}` is not a directory"
        ))),
        _ => Ok(()),
    }
}
