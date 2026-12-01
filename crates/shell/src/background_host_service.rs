// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition adapter for the Settings "Background host" status block: maps
//! the terminal's `HostControl` (ADR 0025) onto the UI-free
//! `BackgroundHostService` contract. Unix only.

use labonair_settings_ui::{
    BackgroundHostService, BackgroundHostSession, BackgroundHostSnapshot, BackgroundHostStatus,
    ServiceFuture,
};
use labonair_terminal::{HostControl, HostState};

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
            let status = match control.status().await? {
                HostState::NotRunning => BackgroundHostStatus::NotRunning,
                HostState::Running { .. } => BackgroundHostStatus::Running,
                HostState::Incompatible { sessions, build_id } => {
                    BackgroundHostStatus::Incompatible { build_id, sessions }
                }
            };
            let sessions = if status == BackgroundHostStatus::NotRunning {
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
            Ok(BackgroundHostSnapshot { status, sessions })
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

    fn stop_all(&self) -> ServiceFuture<()> {
        let control = self.control.clone();
        Box::pin(async move { control.stop_all().await })
    }

    fn restart(&self) -> ServiceFuture<()> {
        let control = self.control.clone();
        Box::pin(async move { control.restart().await })
    }
}
