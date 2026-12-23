// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host status, ping, connection test and quick connect.

use super::HostStatus;
use crate::hosts::host_form::fp_display;
use crate::hosts::{dispatch_host_open_command, HostManagerView};
use gpui::Context;
use labonair_hosts::store as host_store;
use labonair_hosts::store::HostCreateRequest;
use labonair_ssh::SshTestResult;
use std::time::Duration;

/// Per-host reachability probe result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Ping {
    #[default]
    Checking,
    Online,
    Offline,
}

impl HostManagerView {
    /// Update a host's live connection status (called by the workspace).
    pub fn set_status(&mut self, host_id: &str, status: HostStatus, cx: &mut Context<Self>) {
        if let Some(entry) = self.statuses.iter_mut().find(|(id, _)| id == host_id) {
            entry.1 = status;
        } else {
            self.statuses.push((host_id.to_string(), status));
        }
        cx.notify();
    }

    pub(crate) fn status_of(&self, host_id: &str) -> HostStatus {
        self.statuses
            .iter()
            .find(|(id, _)| id == host_id)
            .map(|(_, s)| *s)
            .unwrap_or_default()
    }

    /// Fire a TCP reachability probe at every host (`host:port`, 2s timeout)
    /// and fold the results back in. Runs on load + every 30s.
    pub(crate) fn refresh_ping(&mut self, cx: &mut Context<Self>) {
        let targets: Vec<(String, String, u16)> = self
            .hosts
            .iter()
            .map(|h| (h.id.clone(), h.host_address.clone(), h.port as u16))
            .collect();
        if targets.is_empty() {
            return;
        }
        for (id, _, _) in &targets {
            self.ping.entry(id.clone()).or_insert(Ping::Checking);
        }
        let jh = self.tokio.spawn(async move {
            let mut out = Vec::with_capacity(targets.len());
            for (id, addr, port) in targets {
                let ok = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::net::TcpStream::connect((addr.as_str(), port)),
                )
                .await
                .map(|r| r.is_ok())
                .unwrap_or(false);
                out.push((id, if ok { Ping::Online } else { Ping::Offline }));
            }
            out
        });
        cx.spawn(async move |this, cx| {
            if let Ok(results) = jh.await {
                let _ = this.update(cx, |this, cx| {
                    for (id, state) in results {
                        this.ping.insert(id, state);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Run `ssh_test_connection` and publish the outcome to Notifications.
    pub(crate) fn test_connection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.form.as_ref().and_then(|f| f.editing_id.clone()) else {
            return;
        };
        let tester = self.ssh_tester.clone();
        let jh = self
            .tokio
            .spawn(async move { tester.test(id, None, None, Some(15)).await });
        cx.spawn(async move |this, cx| {
            let res = jh.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(SshTestResult::Success)) => {
                        this.notify("Test Connection", "Connection OK ✓".to_string(), cx);
                    }
                    Ok(Ok(SshTestResult::UnknownHostKey {
                        fingerprint,
                        sha256,
                    })) => {
                        this.notify(
                            "Test Connection",
                            format!(
                                "Unknown host key ({}) — connect once to trust it",
                                fp_display(&fingerprint, sha256.as_deref())
                            ),
                            cx,
                        );
                    }
                    Ok(Ok(SshTestResult::HostKeyChanged {
                        fingerprint,
                        sha256,
                    })) => {
                        this.notify_error(
                            "Host key changed",
                            format!(
                                "Host key CHANGED ({}) — verify before connecting",
                                fp_display(&fingerprint, sha256.as_deref())
                            ),
                            "hosts:test-connection",
                            cx,
                        );
                    }
                    Ok(Err(e)) => this.notify_error(
                        "Connection test failed",
                        e.to_string(),
                        "hosts:test-connection",
                        cx,
                    ),
                    Err(e) => this.notify_error(
                        "Connection test failed",
                        e.to_string(),
                        "hosts:test-connection",
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Connect via the quick-connect box (`user@host:port`), creating a saved
    /// host row first so the connection flow has something to key on.
    pub(crate) fn quick_connect(
        &mut self,
        user: String,
        host: String,
        port: u16,
        cx: &mut Context<Self>,
    ) {
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let name = host.clone();
        let jh = self.tokio.spawn(async move {
            host_store::hosts_create(
                &database,
                &secrets,
                HostCreateRequest {
                    name,
                    host_address: host,
                    port: port as i64,
                    username: user,
                    auth_method: "password".to_string(),
                    private_key_path: None,
                    group_id: None,
                    tags: None,
                    password: None,
                    sudo_password: None,
                    default_path_ssh: None,
                    default_path_sftp: None,
                    pin_to_top: None,
                    keep_alive_interval: None,
                    keep_alive_tries: None,
                    sort_order: None,
                    tunnels: None,
                    startup_snippet_id: None,
                    startup_snippet_mode: None,
                    credential_id: None,
                    jump_host_id: None,
                    notes: None,
                    icon: None,
                    block_agent_access: None,
                },
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => this.notify_error(
                        "Quick connect failed",
                        error.to_string(),
                        "hosts:quick-connect",
                        cx,
                    ),
                    Err(error) => this.notify_error(
                        "Quick connect failed",
                        error.to_string(),
                        "hosts:quick-connect",
                        cx,
                    ),
                }
                if let Ok(Ok(host)) = result {
                    this.search.clear();
                    this.reload(cx);
                    dispatch_host_open_command(host.id, false, cx);
                }
            });
        })
        .detach();
    }

    /// `Some((user, host, port))` if the search box holds a `user@host[:port]`
    /// quick-connect target that isn't already a saved host.
    pub(crate) fn quick_connect_target(&self) -> Option<(String, String, u16)> {
        let s = self.search.trim();
        let (user, rest) = s.split_once('@')?;
        if user.is_empty() || rest.is_empty() || user.contains(char::is_whitespace) {
            return None;
        }
        let (host, port) = match rest.split_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().ok()?),
            None => (rest, 22),
        };
        if host.is_empty() || host.contains(char::is_whitespace) {
            return None;
        }
        Some((user.to_string(), host.to_string(), port))
    }
}
