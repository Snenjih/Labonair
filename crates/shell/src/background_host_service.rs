// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition adapter for the Settings "Session host" live block: maps
//! the terminal's `HostControl` (ADR 0006) onto the UI-free
//! `BackgroundHostService` contract. Unix only.

use labonair_settings_ui::{
    BackgroundHostService, BackgroundHostSession, BackgroundHostSnapshot, BackgroundHostStatus,
    ServiceFuture,
};
use labonair_terminal::{HostControl, Link};

pub(crate) struct DaemonHostService {
    control: HostControl,
}

impl DaemonHostService {
    /// `scrollback_lines`: `terminal.detachedScrollbackLines` as of startup
    /// (the connection's handshake value; the app-wide client is created once).
    pub(crate) fn new(scrollback_lines: u32) -> Self {
        Self {
            control: HostControl::new(labonair_filesystem::paths::data_dir(), scrollback_lines),
        }
    }
}

impl BackgroundHostService for DaemonHostService {
    fn snapshot(&self) -> ServiceFuture<BackgroundHostSnapshot> {
        let control = self.control.clone();
        Box::pin(async move {
            let link = control.status().await;
            let started_at = match &link {
                Link::Connected { host, .. } | Link::Incompatible { host, .. } => {
                    Some(host.started_at)
                }
                Link::Absent | Link::Starting | Link::Unresponsive { .. } | Link::Failed(_) => None,
            };
            let versions = format!(
                "{} \u{b7} App version {}",
                link.describe(),
                labonair_updater::CURRENT_VERSION
            );
            let status = match link {
                Link::Absent | Link::Starting => BackgroundHostStatus::NotRunning,
                Link::Connected { .. } => BackgroundHostStatus::Running,
                Link::Unresponsive { pid } => BackgroundHostStatus::Unresponsive { pid },
                Link::Failed(reason) => BackgroundHostStatus::Failed { reason },
                Link::Incompatible {
                    host,
                    sessions,
                    direction,
                } => BackgroundHostStatus::Incompatible {
                    build_id: host.build_id,
                    sessions,
                    notice: direction.notice(sessions),
                    restartable: direction.can_restart(),
                },
            };
            // An incompatible host cannot list its sessions.
            let sessions = if !matches!(status, BackgroundHostStatus::Running) {
                Vec::new()
            } else {
                control
                    .list()
                    .await?
                    .into_iter()
                    .map(|session| BackgroundHostSession {
                        id: session.id,
                        label: session.label,
                        cwd: session.cwd,
                        foreground: session.foreground,
                        attached: session.attached,
                        attached_count: session.attached_count,
                        exited: session.exited,
                    })
                    .collect()
            };
            Ok(BackgroundHostSnapshot {
                status,
                versions,
                started_at,
                sessions,
            })
        })
    }

    fn kill(&self, id: u64) -> ServiceFuture<()> {
        let control = self.control.clone();
        Box::pin(async move { control.kill(id).await })
    }

    fn remove_exited(&self) -> ServiceFuture<()> {
        let control = self.control.clone();
        Box::pin(async move { control.remove_exited().await })
    }
}
