// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Read-only host lookups for other features.

use crate::hosts::HostManagerView;
use labonair_hosts::{Host, HostPickerRow};

impl HostManagerView {
    /// All known host ids (for session restore).
    pub fn host_ids(&self) -> Vec<String> {
        self.hosts.iter().map(|h| h.id.clone()).collect()
    }

    /// Display name for a host id, if known.
    pub fn host_name(&self, host_id: &str) -> Option<String> {
        self.hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| h.name.clone())
    }

    /// Canonical host rows consumed by command-palette providers.
    pub fn picker_rows(&self) -> Vec<HostPickerRow> {
        self.hosts.iter().map(Host::picker_row).collect()
    }

    /// Canonical recent-host rows consumed by new-tab and palette pickers.
    pub fn recent_picker_rows(&self, n: usize) -> Vec<HostPickerRow> {
        let mut hosts: Vec<&Host> = self.hosts.iter().collect();
        hosts.sort_by(|a, b| {
            b.last_connected_at
                .cmp(&a.last_connected_at)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        hosts.into_iter().take(n).map(Host::picker_row).collect()
    }

    /// Names of the jump hosts a host routes through, outermost first,
    /// excluding the host itself. Stops at a cycle or a missing host.
    pub fn route_labels(&self, host_id: &str) -> Vec<String> {
        let mut seen = vec![host_id];
        let mut labels = Vec::new();
        let mut next = self
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .and_then(|h| h.jump_host_id.as_deref());
        while let Some(jid) = next {
            if seen.contains(&jid) {
                break;
            }
            let Some(jump) = self.hosts.iter().find(|h| h.id == jid) else {
                break;
            };
            seen.push(jid);
            labels.push(jump.name.clone());
            next = jump.jump_host_id.as_deref();
        }
        labels.reverse();
        labels
    }
}
