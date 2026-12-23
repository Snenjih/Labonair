// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! SSH/SFTP session connection, directory loading and error reporting.

use crate::problems;
use crate::view::entries::{sort_entries, Entry};
use crate::view::pane_view::PaneColors;
use crate::view::paths::join_path;
use crate::view::{SftpEvent, SftpView, Side};
use gpui::{ClickEvent, Context, IntoElement, ParentElement, StatefulInteractiveElement};
use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_filesystem::tree;
use labonair_notifications::{notification_center, Notification};
use labonair_settings::{ConnectionsSettings, Settings as _};
use labonair_ssh::{SshConnectRequest, SshEventSink, SshSessionEvent, SshSessionId};
use labonair_ui_kit::{button, log_excerpt, state_screen, ButtonSize, ButtonVariant, Severity};
use serde_json::json;

/// Connection lifecycle of the remote pane.
pub(crate) enum Conn {
    Connecting,
    Ready,
    Error,
}

pub(super) struct QuietSshEventSink;

impl SshEventSink for QuietSshEventSink {
    fn send(&self, _event: SshSessionEvent) -> Result<(), String> {
        Ok(())
    }
}

impl SftpView {
    pub(crate) fn notify_error(
        &self,
        title: &'static str,
        details: String,
        dedupe_key: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.publish_error(title, details, dedupe_key, false, cx);
    }

    pub(crate) fn notify_operation_error(
        &self,
        title: &'static str,
        details: String,
        dedupe_key: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.publish_error(title, details, dedupe_key, true, cx);
    }

    fn publish_error(
        &self,
        title: &'static str,
        details: String,
        dedupe_key: impl Into<String>,
        toast: bool,
        cx: &mut Context<Self>,
    ) {
        let mut notification = Notification::problem_titled(
            &problems::OPERATION_FAILED,
            title,
            "The SFTP operation could not be completed.",
        )
        .source("sftp")
        .details(details)
        .dedupe_key(dedupe_key.into());
        if toast {
            notification = notification.toast_for(std::time::Duration::from_secs(8));
        }
        notification_center(cx).update(cx, |center, cx| {
            center.push(notification, cx);
        });
    }

    /// Re-run the remote connection (used by the connecting screen's Retry).
    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.connect(cx);
    }

    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        self.conn = Conn::Connecting;
        self.conn_log = None;
        let ssh = self.ssh.clone();
        let sftp = self.sftp_session.clone();
        let (sid, hid) = (self.session_id.clone(), self.host_id.clone());
        let conns = ConnectionsSettings::try_get(cx).cloned();
        let connect_timeout_secs = conns
            .as_ref()
            .map(|s| s.connect_timeout_secs())
            .unwrap_or(20);
        let keepalive_interval_secs = conns.as_ref().map(|s| s.keepalive_interval_secs());
        let keepalive_max_failures = conns.as_ref().map(|s| s.keepalive_max_failures());
        let jh = self.tokio.spawn(async move {
            ssh.connect(
                SshConnectRequest {
                    session_id: SshSessionId::new(sid.clone()),
                    host_id: hid,
                    passphrase: None,
                    password: None,
                    initial_cols: None,
                    initial_rows: None,
                    blocks: false,
                    connect_timeout_secs: Some(connect_timeout_secs),
                    keepalive_interval_secs,
                    keepalive_max_failures,
                    route_override: None,
                    auth_sock: None,
                },
                std::sync::Arc::new(QuietSshEventSink),
            )
            .await
            .map_err(|e| e.to_string())?;
            match sftp.open(SshSessionId::new(sid.clone())).await {
                Ok(handle) => Ok(handle),
                Err(error) => {
                    let _ = ssh.disconnect(SshSessionId::new(sid)).await;
                    Err(error.to_string())
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                let sid = this.session_id.clone();
                match res {
                    Ok(handle) => {
                        this.sftp_handle = Some(handle);
                        this.conn = Conn::Ready;
                        this.load_remote(cx);
                        cx.emit(SftpEvent::ConnResult {
                            session_id: sid,
                            error: None,
                        });
                    }
                    Err(e) => {
                        this.conn = Conn::Error;
                        this.notify_operation_error(
                            "SFTP connection failed",
                            e.clone(),
                            format!("sftp:connect:{}", this.session_id),
                            cx,
                        );
                        cx.emit(SftpEvent::ConnResult {
                            session_id: sid,
                            error: Some(e),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_local(&mut self, cx: &mut Context<Self>) {
        self.local.generation += 1;
        let generation = self.local.generation;
        self.local.loading = true;
        let path = self.local.path.clone();
        let show_hidden = self.local.show_hidden;
        cx.spawn(async move |this, cx| {
            let path2 = path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { tree::list_dir_entries_sync(&path2, true) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.local.generation != generation {
                    return;
                }
                this.local.loading = false;
                match res {
                    Ok(list) => {
                        let mut entries: Vec<Entry> = list
                            .into_iter()
                            .map(|d| Entry {
                                name: d.name.clone(),
                                path: join_path(&path, &d.name),
                                size: d.size,
                                modified_at: (d.mtime / 1000) as i64,
                                created_at: (d.created / 1000) as i64,
                                is_dir: matches!(d.kind, tree::EntryKind::Dir),
                                is_symlink: matches!(d.kind, tree::EntryKind::Symlink),
                                symlink_target: None,
                                permissions: String::new(),
                                is_parent_link: false,
                            })
                            .collect();
                        sort_entries(&mut entries);
                        this.local.entries = entries;
                    }
                    Err(e) => {
                        this.local.entries.clear();
                        this.notify_error(
                            "Local directory load failed",
                            e,
                            format!("sftp:local-load:{}", this.local.path),
                            cx,
                        );
                    }
                }
                let _ = show_hidden;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_remote(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.conn, Conn::Ready) {
            return;
        }
        self.remote.generation += 1;
        let generation = self.remote.generation;
        self.remote.loading = true;
        let Some(handle) = self.sftp_handle.clone() else {
            return;
        };
        let browser = self.sftp_browser.clone();
        let path = self.remote.path.clone();
        // Hidden for the first 300ms so quick listings never flash the bar.
        let activity = try_activity_center(cx).map(|center| {
            let draft = ActivityDraft::new(
                ActivityKind::FileJob,
                "sftp",
                format!("Loading {path}\u{2026}"),
            )
            .show_after(std::time::Duration::from_millis(300));
            let id = center.update(cx, |center, cx| center.begin(draft, cx));
            (center, id)
        });
        let jh = self.tokio.spawn(async move {
            browser
                .read_dir(handle, path)
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            if let Some((center, id)) = activity {
                center.update(cx, |center, cx| center.finish(id, cx)).ok();
            }
            let _ = this.update(cx, |this, cx| {
                if this.remote.generation != generation {
                    return;
                }
                this.remote.loading = false;
                match res {
                    Ok(list) => {
                        let mut entries: Vec<Entry> =
                            list.into_iter().map(Entry::from_remote).collect();
                        sort_entries(&mut entries);
                        this.remote.entries = entries;
                    }
                    Err(e) => {
                        this.remote.entries.clear();
                        this.notify_error(
                            "Remote directory load failed",
                            e,
                            format!("sftp:remote-load:{}:{}", this.session_id, this.remote.path),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn reload(&mut self, side: Side, cx: &mut Context<Self>) {
        match side {
            Side::Local => self.load_local(cx),
            Side::Remote => self.load_remote(cx),
        }
    }

    /// The SSH connection behind the browser is gone or never came up.
    pub(crate) fn render_conn_error(
        &self,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let log_header = button("sftp-log", c.palette, ButtonVariant::Subtle, ButtonSize::Xs)
            .child(if self.conn_log.is_some() {
                "Hide connection log"
            } else {
                "Show connection log"
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                if this.conn_log.take().is_none() {
                    cx.emit(SftpEvent::RequestLog {
                        session_id: this.session_id.clone(),
                    });
                }
                cx.notify();
            }));
        let log_body = self.conn_log.as_deref().map(|lines| {
            log_excerpt(
                "sftp-conn-log",
                lines,
                "No connection log was recorded.",
                c.palette,
                cx,
            )
            .into_any_element()
        });
        let card = state_screen(Severity::Error, c.palette, problems::SFTP_UNAVAILABLE.title)
            .child(problems::SFTP_UNAVAILABLE.detail)
            .log(log_header, log_body)
            .action(
                button(
                    "sftp-edit-host",
                    c.palette,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Edit host")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    let id = this.commands.edit_host;
                    (this.commands.dispatch_app)(id, json!({ "host": this.host_id.clone() }), cx)
                })),
            )
            .action(
                button(
                    "sftp-retry",
                    c.palette,
                    ButtonVariant::Action,
                    ButtonSize::Xs,
                )
                .child("Reconnect")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.connect(cx))),
            );
        card.into_any_element()
    }

    /// The SSH connection dropped underneath the browser.
    pub fn connection_lost(&mut self, cx: &mut Context<Self>) {
        if matches!(self.conn, Conn::Ready) {
            self.conn = Conn::Error;
            cx.notify();
        }
    }

    /// Show `lines` inside the connection notice.
    pub fn show_connection_log(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        self.conn_log = Some(lines);
        cx.notify();
    }
}
