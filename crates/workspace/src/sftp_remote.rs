// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Workspace` behavior for SFTP panes: connection events, opening remote files
//! and the editor tabs on remote-edit temp copies.

use crate::pane_kind::PaneKind;
use crate::ssh_connection::ConnectionState;
use crate::tabs::TabData;
use gpui::{Context, Entity, Task, Window};
use labonair_commands_core::{CommandError, CommandResult};
use labonair_sftp_ui::SftpEvent;
use labonair_transfers::TransferDirection;

use crate::{SftpOpen, Workspace};

impl Workspace {
    pub(crate) fn open_sftp_target(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<SftpOpen, labonair_commands_core::CommandError> {
        let existing = self.panes.sftps().map(|(id, _)| id).find(|id| {
            self.tabs
                .read(cx)
                .get(*id)
                .and_then(|t| t.data.host_id.clone())
                == Some(host_id.clone())
        });
        if let Some(tab_id) = existing {
            self.tabs.update(cx, |s, cx| s.set_active(tab_id, cx));
            self.focus_active(window, cx);
            return Ok(SftpOpen::Ready(tab_id, self.focused_pane(tab_id)));
        }

        if !self.can_publish_now(cx) {
            return Err(labonair_commands_core::CommandError::unavailable(
                "The Workspace is not connected to the session server yet.",
            ));
        }
        self.publish_sftp_tab(host_id, cx)
            .map(SftpOpen::Pending)
            .ok_or_else(|| {
                labonair_commands_core::CommandError::failed("the SFTP tab could not be opened")
            })
    }

    pub(crate) fn on_sftp_event(&mut self, ev: &SftpEvent, cx: &mut Context<Self>) {
        match ev {
            SftpEvent::RequestLog { session_id } => {
                let log = self
                    .ssh_store(cx)
                    .read(cx)
                    .get(session_id)
                    .map(|c| c.log.clone())
                    .unwrap_or_default();
                if let Some(view) = self.sftp_view_of(session_id) {
                    view.update(cx, |view, cx| view.show_connection_log(log, cx));
                }
            }
            SftpEvent::LocationChanged(_) => cx.notify(),
            SftpEvent::ConnResult { session_id, error } => {
                if error.is_none() {
                    if let Some(host_id) = self
                        .ssh_store(cx)
                        .read(cx)
                        .get(session_id)
                        .map(|e| e.host_id.clone())
                    {
                        self.ssh_ui
                            .port_forwards
                            .update(cx, |f, cx| f.attach_host(session_id, &host_id, cx));
                    }
                }
                self.ssh_store(cx).update(cx, |s, cx| match error {
                    None => s.set_state(session_id, ConnectionState::Connected, cx),
                    Some(msg) => {
                        // Only surface the error screen if we never connected.
                        let connected = s
                            .get(session_id)
                            .map(|e| e.state == ConnectionState::Connected)
                            .unwrap_or(false);
                        if !connected {
                            s.set_error(session_id, msg.clone(), cx);
                        }
                    }
                });
            }
        }
    }

    pub(crate) fn sftp_view_for_public_id(
        &self,
        pane_id: &str,
    ) -> Result<gpui::Entity<labonair_sftp_ui::SftpView>, labonair_commands_core::CommandError>
    {
        let Some((_, record)) = self
            .panes
            .records()
            .find(|(_, record)| crate::command_exec::pane_public(record.public_id) == pane_id)
        else {
            return Err(labonair_commands_core::CommandError::no_target(
                "the SFTP pane no longer exists",
            ));
        };
        record
            .sftp
            .as_ref()
            .map(|sftp| sftp.view.clone())
            .ok_or_else(|| {
                labonair_commands_core::CommandError::unavailable(
                    "the target pane is not an SFTP browser",
                )
            })
    }

    pub(crate) fn open_sftp_remote_file(
        &mut self,
        pane_id: &str,
        path: String,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let view = match self.sftp_view_for_public_id(pane_id) {
            Ok(view) => view,
            Err(error) => return Task::ready(Err(error)),
        };
        let (session_id, host_id) = {
            let view = view.read(cx);
            if view.sftp_handle().is_none() {
                return Task::ready(Err(labonair_commands_core::CommandError::unavailable(
                    "the SFTP session is not connected",
                )));
            }
            (view.session_id().to_owned(), view.host_id().to_owned())
        };
        let task = self.stage_remote_edit_for_command(session_id, path, host_id, cx);
        cx.spawn(async move |_, _cx| {
            task.await
                .map(|()| serde_json::Value::Null)
                .map_err(CommandError::failed)
        })
    }

    /// Open `remote_path` of the live SSH session `ssh_id` (Explorer sidebar
    /// on an SSH tab) in the editor; saving uploads it back to the host.
    pub fn open_remote_file(
        &mut self,
        ssh_id: String,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host_id) = self.panes.ssh_by_id(&ssh_id).map(|t| t.host_id.clone()) else {
            return;
        };
        self.stage_remote_edit(ssh_id, remote_path, host_id, cx);
    }

    /// Open the temp copy of a remote file; an already open one is focused.
    fn stage_remote_edit(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        let (open, task) = self.remote_edits.update(cx, |edits, cx| {
            edits.stage(session_id, remote_path, host_id, true, cx)
        });
        if let Some(slot) = open {
            self.tabs.update(cx, |s, cx| s.set_active(slot, cx));
        } else {
            task.detach();
        }
    }

    fn stage_remote_edit_for_command(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let (open, task) = self.remote_edits.update(cx, |edits, cx| {
            edits.stage(session_id, remote_path, host_id, false, cx)
        });
        if let Some(slot) = open {
            self.tabs.update(cx, |s, cx| s.set_active(slot, cx));
            Task::ready(Ok(()))
        } else {
            task
        }
    }

    /// Open an editor tab on a remote-edit temp copy and register it so a
    /// save uploads it back to the host.
    pub(crate) fn open_remote_edit(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        temp_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Already open → just activate.
        if let Some(tab_id) = self.remote_edits.read(cx).slot_of_temp(&temp_path) {
            self.tabs.update(cx, |s, cx| s.set_active(tab_id, cx));
            self.focus_active(window, cx);
            return;
        }

        let base = std::path::Path::new(&remote_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = s.open(
                PaneKind::Editor,
                TabData {
                    path: Some(temp_path.clone()),
                    host_id: Some(host_id.clone()),
                    ..TabData::default()
                },
                cx,
            );
            s.set_custom_title(id, Some(format!("{base} (remote)")), cx);
            id
        });
        let view = self.new_editor_view(tab_id, cx);
        self.watch_editor(tab_id, &view, cx);
        view.update(cx, |e, cx| {
            e.open_path(std::path::PathBuf::from(&temp_path), cx)
        });
        self.editors.insert(tab_id, view);
        self.remote_edits.update(cx, |edits, _| {
            edits.register(tab_id, session_id, remote_path, host_id, temp_path)
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Refresh the SFTP pane affected by a completed transfer. Transfer
    /// lifecycle state belongs to the transfers module; Workspace only owns
    /// the tab-local view refresh because it owns SFTP tab entities.
    pub fn refresh_sftp_after_transfer(
        &mut self,
        session_id: &str,
        direction: TransferDirection,
        cx: &mut Context<Self>,
    ) {
        let remote = matches!(direction, TransferDirection::Upload);
        let view = self
            .panes
            .sftps()
            .map(|(_, s)| &s.view)
            .find(|view| view.read(cx).session_id() == session_id)
            .cloned();
        if let Some(view) = view {
            view.update(cx, |view, cx| view.reload_side(remote, cx));
        }
    }

    pub(crate) fn sftp_view_of(
        &self,
        session_id: &str,
    ) -> Option<Entity<labonair_sftp_ui::SftpView>> {
        self.panes
            .sftps()
            .find(|(_, s)| s.session_id == session_id)
            .map(|(_, s)| s.view.clone())
    }
}
