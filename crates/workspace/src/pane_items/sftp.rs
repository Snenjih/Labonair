// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! SFTP pane adapter: the dual-pane browser. A split opens a new browser on
//! the same host with its own SFTP session.

use std::rc::Rc;

use gpui::{AnyElement, App, AppContext, Context, IntoElement, SharedString, Styled, Window};
use labonair_commands_core::CommandTarget;
use labonair_ssh::SshSessionId;
use labonair_ui_kit::HeaderContribution;

use super::{PaneSpec, SplitCloneError};
use crate::pane::PaneId;
use crate::pane_record::SftpPane;
use crate::ssh_connection::ConnectionKind;
use crate::Workspace;
use labonair_sftp_ui::{SftpCommandDispatch, SftpEvent, SftpServices, SftpView};

impl Workspace {
    pub(crate) fn sftp_pane_spec(&self, pane: PaneId, cx: &App, spec: &mut PaneSpec) {
        if let Some(view) = self.panes.sftp(pane).map(|s| &s.view) {
            let view = view.read(cx);
            spec.title = SharedString::from(view.host_label().to_string());
        }
    }

    pub(crate) fn sftp_pane_header(
        &mut self,
        pane: PaneId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HeaderContribution {
        match self.panes.sftp(pane).map(|s| s.view.clone()) {
            Some(view) => view.update(cx, |view, cx| view.pane_header(cx)),
            None => HeaderContribution::default(),
        }
    }

    pub(super) fn sftp_pane_body(&mut self, pane: PaneId, cx: &mut Context<Self>) -> AnyElement {
        if let Some(session_id) = self.panes.sftp(pane).map(|s| s.session_id.clone()) {
            if let Some(entry) = self
                .ssh_store(cx)
                .read(cx)
                .get(&session_id)
                .filter(|e| e.state.is_blocking())
                .cloned()
            {
                return self.ssh_ui.connect.update(cx, |c, cx| c.screen(entry, cx));
            }
        }
        match self.panes.sftp(pane).map(|s| &s.view) {
            Some(view) => view.clone().into_any_element(),
            None => gpui::div().size_full().into_any_element(),
        }
    }

    pub(super) fn clone_sftp_pane(
        &mut self,
        source: PaneId,
        new_id: PaneId,
        cx: &mut Context<Self>,
    ) -> Result<(), SplitCloneError> {
        let (host_id, label) = self
            .panes
            .sftp(source)
            .map(|s| &s.view)
            .map(|v| {
                let v = v.read(cx);
                (v.host_id().to_string(), v.host_label())
            })
            .ok_or_else(|| SplitCloneError::Failed("The SFTP browser is not available.".into()))?;
        let session_id = uuid::Uuid::new_v4().to_string();
        self.ssh_store(cx).update(cx, |s, cx| {
            s.begin(
                session_id.clone(),
                host_id.clone(),
                label.to_string(),
                ConnectionKind::Sftp,
                Vec::new(),
                cx,
            );
        });
        let view = self.new_sftp_view(new_id, session_id.clone(), host_id, label, cx);
        self.panes.record_mut(new_id).sftp = Some(SftpPane { view, session_id });
        Ok(())
    }

    pub(crate) fn new_sftp_view(
        &mut self,
        pane: PaneId,
        session_id: String,
        host_id: String,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<SftpView> {
        let label: SharedString = label.into();
        let pane_id = crate::command_exec::pane_public(self.panes.record_mut(pane).public_id);
        let target = CommandTarget {
            pane: Some(pane_id),
            ..CommandTarget::default()
        };
        let commands = SftpCommandDispatch {
            open_local_file: labonair_editor::command_ids::OPEN_FILE,
            edit_host: labonair_hosts::command_ids::HOST_EDIT,
            new_terminal: crate::command_ids::TAB_NEW_TERMINAL,
            new_ssh: labonair_hosts::command_ids::NEW_SSH_TAB,
            dispatch_app: Rc::new(|id, args, cx| labonair_commands::dispatch_user(cx, id, args)),
            dispatch_pane: Rc::new(move |id, args, cx| {
                labonair_commands::dispatch_user_to(cx, id, args, target.clone())
            }),
        };
        let transfers = self.transfers.clone();
        let view = cx.new(|cx| {
            SftpView::new(
                SftpServices {
                    ssh: self.remote_services.ssh.clone(),
                    ssh_remote: self.remote_services.ssh_remote.clone(),
                    sftp_session: self.remote_services.sftp_session.clone(),
                    sftp_browser: self.remote_services.sftp_browser.clone(),
                    transfers,
                    commands,
                },
                self.tokio.clone(),
                self.theme.clone(),
                session_id,
                host_id,
                label,
                cx,
            )
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&view, |this, _view, ev: &SftpEvent, cx| {
            this.on_sftp_event(ev, cx)
        })
        .detach();
        view
    }

    /// Close the SFTP / SSH session of a removed SFTP pane.
    pub(super) fn retire_sftp_pane(&mut self, pane: Option<SftpPane>, cx: &mut Context<Self>) {
        let Some(SftpPane { view, session_id }) = pane else {
            return;
        };
        let sftp_handle = view.read(cx).sftp_handle();
        self.ssh_ui
            .port_forwards
            .update(cx, |f, _| f.release_host(&session_id));
        self.ssh_store(cx)
            .update(cx, |s, cx| s.remove(&session_id, cx));
        let sftp = self.remote_services.sftp_session.clone();
        let ssh = self.remote_services.ssh.clone();
        self.tokio.spawn(async move {
            if let Some(handle) = sftp_handle {
                let _ = sftp.close(handle).await;
            }
            let _ = ssh.disconnect(SshSessionId::new(session_id)).await;
        });
    }
}
