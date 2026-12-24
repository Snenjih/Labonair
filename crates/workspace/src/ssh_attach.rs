// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Workspace` behavior for SSH terminals: connection events, connecting a
//! host and attaching or reconnecting the terminal pane that shows it.

use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::ssh_connect::SshConnectEvent;
use crate::ssh_connection::ConnectionKind;
use crate::tabs::TabData;
use gpui::{Context, Window};
use labonair_hosts_host::HostStatus;
use labonair_ssh::SshConnectionEvent;
use labonair_terminal::{
    RemoteFeed, SessionHandle, SessionId, SessionOptions, SshHostedHost, TermDimensions,
    TerminalColors,
};

use crate::{
    emulator_session_options, report_session_host_unavailable, ssh_route_title,
    terminal_emulator_config, AttachOutcome, PaneEntry, SshPaneSession, SshTab, Workspace,
    SERVER_STOPPED_REASON,
};

impl Workspace {
    pub(crate) fn handle_ssh_event(&mut self, ev: SshConnectionEvent, cx: &mut Context<Self>) {
        self.ssh_ui
            .connect
            .update(cx, |c, cx| c.handle_event(ev.clone(), cx));
        match ev {
            SshConnectionEvent::SessionEstablished { session_id, .. } => {
                if let Some(host) = self.panes.ssh_by_id(&session_id).map(|t| t.host_id.clone()) {
                    self.set_host_status(&host, HostStatus::Connected, cx);
                    self.ssh_ui
                        .port_forwards
                        .update(cx, |f, cx| f.attach_host(&session_id, &host, cx));
                }
                let queued = self
                    .ssh_ui
                    .connect
                    .update(cx, |c, _| c.take_queued_input(&session_id));
                let handle = self
                    .panes
                    .ssh_by_id(&session_id)
                    .and_then(|t| self.panes.terminal(t.pane_id))
                    .and_then(|e| self.registry.handle(e.session_id));
                if let Some(handle) = handle {
                    for input in queued {
                        let _ = handle.write(input.as_bytes());
                    }
                }
            }
            SshConnectionEvent::ConnectionLost { session_id } => {
                if let Some(host) = self.panes.ssh_by_id(&session_id).map(|t| t.host_id.clone()) {
                    self.set_host_status(&host, HostStatus::Failed, cx);
                }
                self.ssh_ui
                    .port_forwards
                    .update(cx, |f, _| f.release_host(&session_id));
                if let Some(view) = self.sftp_view_of(&session_id) {
                    view.update(cx, |view, cx| view.connection_lost(cx));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn on_ssh_connect_event(&mut self, event: &SshConnectEvent, cx: &mut Context<Self>) {
        match event {
            SshConnectEvent::Failed { host_id } => {
                self.set_host_status(host_id, HostStatus::Failed, cx)
            }
            SshConnectEvent::Close { ssh_id } => {
                let pane = self.panes.ssh_by_id(ssh_id).map(|t| t.pane_id).or_else(|| {
                    self.panes
                        .sftps()
                        .find(|(_, s)| s.session_id == *ssh_id)
                        .map(|(pane, _)| pane)
                });
                if let Some(pane) = pane {
                    let pane = self.public_pane_id(pane);
                    labonair_commands::dispatch_user_to(
                        cx,
                        crate::command_ids::PANE_CLOSE,
                        serde_json::Value::Null,
                        labonair_commands_core::CommandTarget {
                            pane: Some(pane),
                            ..labonair_commands_core::CommandTarget::default()
                        },
                    );
                }
            }
            SshConnectEvent::EditHost { host_id } => {
                labonair_commands::dispatch_user(
                    cx,
                    labonair_hosts::command_ids::HOST_EDIT,
                    serde_json::json!({"host": host_id}),
                );
            }
            SshConnectEvent::RetrySftp { ssh_id } => {
                if let Some(view) = self.sftp_view_of(ssh_id) {
                    view.update(cx, |v, cx| v.reconnect(cx));
                }
            }
            SshConnectEvent::RestartHostThenRetry { ssh_id, is_sftp } => {
                let retry_id = ssh_id.clone();
                let is_sftp = *is_sftp;
                let ssh_connect = self.ssh_ui.connect.clone();
                let task = labonair_commands::dispatch(
                    cx,
                    labonair_terminal::command_ids::RESTART_BACKGROUND_HOST,
                    serde_json::Value::Null,
                    labonair_commands_core::Actor::User,
                    labonair_commands_core::CommandTarget::default(),
                );
                cx.spawn(async move |_, cx| match task.await {
                    Ok(_) => {
                        ssh_connect
                            .update(cx, |connect, cx| connect.retry(&retry_id, is_sftp, cx))
                            .ok();
                    }
                    Err(error)
                        if error.code == labonair_commands_core::CommandErrorCode::Cancelled => {}
                    Err(error) => {
                        let note = if labonair_terminal::SkewDirection::from_text(&error.message)
                            == Some(labonair_terminal::SkewDirection::AppOlder)
                        {
                            crate::host_sessions_notices::app_older(error.message)
                        } else {
                            crate::host_sessions_notices::host_restart_failed(error.message)
                        };
                        cx.update(|cx| {
                            labonair_notifications::notification_center(cx)
                                .update(cx, |center, cx| center.push(note, cx))
                        })
                        .ok();
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn set_host_status(&mut self, host_id: &str, status: HostStatus, cx: &mut Context<Self>) {
        self.host_view.set_status(host_id, status, cx);
    }

    /// Open an SSH terminal tab for `host_id` and start the connection. Returns
    /// the backend SSH session id (`ssh_id`) of the new tab, or `None` if the
    /// terminal session could not be created.
    pub(crate) fn connect_host(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.connect_host_with(host_id, None, window, cx)
    }

    /// [`Self::connect_host`] with an optional one-off jump route (outermost
    /// hop first) replacing the stored chain; kept per tab for reconnects,
    /// never persisted.
    pub(crate) fn connect_host_with(
        &mut self,
        host_id: String,
        route_override: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (ssh_id, session_id, feed, handle) = self.new_ssh_session(&host_id, cx)?;
        let host_label = self
            .host_view
            .host_name(&host_id, cx)
            .unwrap_or_else(|| host_id.clone());
        let route = match &route_override {
            Some(ids) => ids
                .iter()
                .map(|id| {
                    self.host_view
                        .host_name(id, cx)
                        .unwrap_or_else(|| id.clone())
                })
                .collect(),
            None => self.host_view.route_labels(&host_id, cx),
        };
        if let Some(ids) = route_override {
            self.ssh_ui
                .connect
                .update(cx, |c, _| c.set_route_override(&ssh_id, ids));
        }
        let tab_title = ssh_route_title(&host_label, &route);
        let pane_id = self.alloc_pane();
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = s.open(
                PaneKind::Terminal,
                TabData {
                    session_id: Some(session_id),
                    host_id: Some(host_id.clone()),
                    ..TabData::default()
                },
                cx,
            );
            s.set_custom_title(id, Some(tab_title.clone()), cx);
            id
        });
        self.layouts.insert(tab_id, WorkspaceLayout::new(pane_id));
        self.attach_ssh_terminal(
            SshPaneSession {
                host_id,
                ssh_id: ssh_id.clone(),
                session_id,
                feed,
                handle,
            },
            pane_id,
            tab_id,
            window,
            cx,
        );
        Some(ssh_id)
    }

    /// Create the remote terminal session for `host_id`: a registry session
    /// hosted by the background host (ADR 0006, ADR 0007), whose SSH
    /// connection lives there too. Nothing is connected yet. When the host
    /// cannot be used no session exists and the problem is reported.
    pub(crate) fn new_ssh_session(
        &mut self,
        _host_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<(String, SessionId, RemoteFeed, SessionHandle)> {
        if self.session_server_down(cx) {
            report_session_host_unavailable(
                "The SSH session could not be started.",
                "ssh",
                SERVER_STOPPED_REASON.to_string(),
                cx,
            );
            return None;
        }
        let ssh_id = uuid::Uuid::new_v4().to_string();
        let colors = self.theme_colors(cx);
        let options = emulator_session_options(terminal_emulator_config(cx));
        match self.new_hosted_ssh_session(&ssh_id, colors, options) {
            Ok((session_id, feed, handle)) => Some((ssh_id, session_id, feed, handle)),
            Err(err) => {
                report_session_host_unavailable(
                    "The SSH session could not be started.",
                    "ssh",
                    err,
                    cx,
                );
                None
            }
        }
    }

    /// A registry session for the SSH pane `ssh_id` whose connection will live
    /// in the background host, reached when the pane connects. The pane tag is the SSH session id: it is how a
    /// restart finds the session again.
    fn new_hosted_ssh_session(
        &self,
        ssh_id: &str,
        colors: TerminalColors,
        options: SessionOptions,
    ) -> Result<(SessionId, RemoteFeed, SessionHandle), String> {
        let host = SshHostedHost::deferred(self.daemon_services.clone(), ssh_id, ssh_id);
        self.registry_hosted_ssh(&host, colors, options)
    }

    pub(crate) fn registry_hosted_ssh(
        &self,
        host: &SshHostedHost,
        colors: TerminalColors,
        options: SessionOptions,
    ) -> Result<(SessionId, RemoteFeed, SessionHandle), String> {
        let session_id =
            self.registry
                .create_with_host(host, colors, TermDimensions::new(80, 24), options)?;
        let handle = self
            .registry
            .handle(session_id)
            .ok_or_else(|| "session vanished".to_string())?;
        let feed = host
            .feed()
            .ok_or_else(|| "hosted session has no feed".to_string())?;
        Ok((session_id, feed, handle))
    }

    /// Show `session_id` in terminal pane `pane_id` of `tab_id` and start the
    /// connection (loading screen, prompts and tunnels follow from there).
    pub(crate) fn attach_ssh_terminal(
        &mut self,
        ssh: SshPaneSession,
        pane_id: PaneId,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach_ssh_terminal_with(ssh, pane_id, tab_id, None, window, cx);
    }

    /// [`Self::attach_ssh_terminal`]. `adopted` = the SSH session is already
    /// alive in the background host (restore): once the attach succeeds it
    /// shows as connected (or lost) instead of connecting again, and if it
    /// fails the pane connects anew.
    pub(crate) fn attach_ssh_terminal_with(
        &mut self,
        ssh: SshPaneSession,
        pane_id: PaneId,
        tab_id: u64,
        adopted: Option<(bool, AttachOutcome)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SshPaneSession {
            host_id,
            ssh_id,
            session_id,
            feed,
            handle,
        } = ssh;
        let (host_label, route) = (
            self.host_view
                .host_name(&host_id, cx)
                .unwrap_or_else(|| host_id.clone()),
            self.host_view.route_labels(&host_id, cx),
        );
        let view = self.new_terminal_view(handle, tab_id, pane_id, window, cx);
        view.update(cx, |v, _| v.set_reconnectable(true));
        cx.subscribe_in(
            &view,
            window,
            move |this, _, _: &crate::views::terminal::ReconnectRequested, window, cx| {
                this.reconnect_ssh_pane(pane_id, window, cx)
            },
        )
        .detach();
        self.panes.set_terminal(
            pane_id,
            PaneEntry {
                session_id,
                view,
                // SSH panes are not persisted with scrollback.
                scrollback_id: uuid::Uuid::new_v4().to_string(),
            },
        );
        self.panes.record_mut(pane_id).ssh = Some(SshTab {
            ssh_id: ssh_id.clone(),
            host_id: host_id.clone(),
            tab_id,
            pane_id,
        });
        self.ssh_ui
            .connect
            .update(cx, |c, _| c.set_target(&ssh_id, host_id.clone(), feed));
        self.ssh_store(cx).update(cx, |s, cx| {
            s.begin(
                ssh_id.clone(),
                host_id.clone(),
                host_label.clone(),
                ConnectionKind::Terminal,
                route.clone(),
                cx,
            );
        });
        match adopted {
            None => {
                self.set_host_status(&host_id, HostStatus::Connecting, cx);
                self.ssh_ui
                    .connect
                    .update(cx, |c, cx| c.connect(ssh_id, None, None, cx));
            }
            Some((connected, attached)) => cx
                .spawn_in(window, async move |this, cx| {
                    let Ok(attached) = attached.await else {
                        return;
                    };
                    this.update_in(cx, |this, window, cx| {
                        let current = this
                            .panes
                            .terminal(pane_id)
                            .is_some_and(|e| e.session_id == session_id);
                        if !current {
                            return;
                        }
                        if let Err(error) = attached {
                            tracing::warn!(%error, "could not attach the hosted SSH session");
                            this.reconnect_ssh_pane(pane_id, window, cx);
                            return;
                        }
                        // No connect: the same state change the host's
                        // `session_established` / `ssh_connection_lost` replay
                        // would cause (it may have arrived before this pane
                        // existed).
                        let event = if connected {
                            SshConnectionEvent::SessionEstablished {
                                session_id: ssh_id,
                                default_path: None,
                            }
                        } else {
                            SshConnectionEvent::ConnectionLost { session_id: ssh_id }
                        };
                        this.handle_ssh_event(event, cx);
                    })
                    .ok();
                })
                .detach(),
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Enter in a closed SSH pane: start a fresh connection to the same host
    /// in that pane (a closed remote session cannot be restarted in place).
    pub(crate) fn reconnect_ssh_pane(
        &mut self,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((old_session, host_id, tab_id, old_ssh_id)) =
            self.panes.record(pane_id).and_then(|r| {
                let (t, entry) = (r.ssh.as_ref()?, r.terminal.as_ref()?);
                Some((
                    entry.session_id,
                    t.host_id.clone(),
                    t.tab_id,
                    t.ssh_id.clone(),
                ))
            })
        else {
            return;
        };
        let Some((ssh_id, session_id, feed, handle)) = self.new_ssh_session(&host_id, cx) else {
            return;
        };
        self.ssh_ui
            .port_forwards
            .update(cx, |f, _| f.release_host(&old_ssh_id));
        self.ssh_ui
            .connect
            .update(cx, |c, cx| c.forget(&old_ssh_id, cx));
        self.registry.close(old_session);
        self.tabs.update(cx, |s, cx| {
            if let Some(tab) = s
                .get(tab_id)
                .filter(|t| t.data.session_id == Some(old_session))
            {
                let cwd = tab.data.cwd.clone();
                s.set_session(tab_id, session_id, cwd, cx);
            }
        });
        self.attach_ssh_terminal(
            SshPaneSession {
                host_id,
                ssh_id,
                session_id,
                feed,
                handle,
            },
            pane_id,
            tab_id,
            window,
            cx,
        );
    }
}
