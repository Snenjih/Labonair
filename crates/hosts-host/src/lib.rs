// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host-view contract between `labonair-workspace` and the Hosts UI.
//!
//! The workspace needs to read the host catalog (ids, names, jump-host labels,
//! picker rows) and push two live snapshots back (connection status, active
//! forward states). Before this crate existed it held an `Entity<HostManagerView>`
//! and called that view's methods directly, coupling the workspace to the
//! Hosts *UI* crate. [`HostView`] replaces that entity with a narrow set of
//! injected callbacks, mirroring `labonair-explorer-host` /
//! `labonair-snippets-host`. The composition root builds the host from the
//! active `HostManagerView`; the workspace never sees a Hosts-UI type.

use std::rc::Rc;

use std::collections::HashMap;

use gpui::App;
use labonair_forwards::SavedForward;
use labonair_hosts::HostPickerRow;
use labonair_ssh::{ForwardId, ForwardState};

/// Live state of one running forward, as the Hosts forwards tab shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardLive {
    pub state: ForwardState,
    /// Actual listen port (differs from the saved one for port 0).
    pub bound_port: Option<u16>,
}

/// Live connection status for a saved host, tracked off the SSH event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

impl HostStatus {
    /// Short label for the host-list item's status pill.
    pub fn label(self) -> &'static str {
        match self {
            HostStatus::Disconnected => "offline",
            HostStatus::Connecting => "connecting\u{2026}",
            HostStatus::Connected => "connected",
            HostStatus::Failed => "failed",
        }
    }
}

pub type HostIdsFn = Rc<dyn Fn(&App) -> Vec<String>>;
pub type RouteLabelsFn = Rc<dyn Fn(&str, &App) -> Vec<String>>;
pub type HostNameFn = Rc<dyn Fn(&str, &App) -> Option<String>>;
pub type PickerRowsFn = Rc<dyn Fn(&App) -> Vec<HostPickerRow>>;
pub type RecentPickerRowsFn = Rc<dyn Fn(usize, &App) -> Vec<HostPickerRow>>;
pub type SetStatusFn = Rc<dyn Fn(&str, HostStatus, &mut App)>;
pub type SetForwardStatesFn = Rc<dyn Fn(HashMap<ForwardId, ForwardLive>, &mut App)>;
pub type SavedForwardsFn = Rc<dyn Fn(&str, &App) -> Vec<SavedForward>>;
pub type SaveForwardFn = Rc<dyn Fn(&str, SavedForward, &mut App)>;

/// Narrow composition contract between the workspace and the Hosts UI.
/// The composition root fills in every callback.
#[derive(Clone)]
pub struct HostView {
    pub host_ids: HostIdsFn,
    pub host_name: HostNameFn,
    pub route_labels: RouteLabelsFn,
    pub picker_rows: PickerRowsFn,
    pub recent_picker_rows: RecentPickerRowsFn,
    pub set_status: SetStatusFn,
    pub set_forward_states: SetForwardStatesFn,
    pub saved_forwards: SavedForwardsFn,
    pub save_forward: SaveForwardFn,
}

impl HostView {
    /// A host that knows nothing. For headless views and tests.
    pub fn disconnected() -> Self {
        Self {
            host_ids: Rc::new(|_| Vec::new()),
            host_name: Rc::new(|_, _| None),
            route_labels: Rc::new(|_, _| Vec::new()),
            picker_rows: Rc::new(|_| Vec::new()),
            recent_picker_rows: Rc::new(|_, _| Vec::new()),
            set_status: Rc::new(|_, _, _| {}),
            set_forward_states: Rc::new(|_, _| {}),
            saved_forwards: Rc::new(|_, _| Vec::new()),
            save_forward: Rc::new(|_, _, _| {}),
        }
    }

    /// All known host ids (session restore).
    pub fn host_ids(&self, cx: &App) -> Vec<String> {
        (self.host_ids)(cx)
    }

    /// Display name for a host id, if known.
    pub fn host_name(&self, host_id: &str, cx: &App) -> Option<String> {
        (self.host_name)(host_id, cx)
    }

    /// Jump-host names for a host id, outermost first (empty = direct).
    pub fn route_labels(&self, host_id: &str, cx: &App) -> Vec<String> {
        (self.route_labels)(host_id, cx)
    }

    /// Canonical host rows for command-palette / new-tab pickers.
    pub fn picker_rows(&self, cx: &App) -> Vec<HostPickerRow> {
        (self.picker_rows)(cx)
    }

    /// Canonical recent-host rows.
    pub fn recent_picker_rows(&self, n: usize, cx: &App) -> Vec<HostPickerRow> {
        (self.recent_picker_rows)(n, cx)
    }

    /// Push a host's live connection status into the host manager panel.
    pub fn set_status(&self, host_id: &str, status: HostStatus, cx: &mut App) {
        (self.set_status)(host_id, status, cx);
    }

    /// Upsert a saved forward into a host's `tunnels` column (Hosts owns the write).
    pub fn save_forward(&self, host_id: &str, forward: SavedForward, cx: &mut App) {
        (self.save_forward)(host_id, forward, cx);
    }

    /// Replace the live forward-state snapshot (running forwards by id).
    pub fn set_forward_states(&self, states: HashMap<ForwardId, ForwardLive>, cx: &mut App) {
        (self.set_forward_states)(states, cx);
    }

    /// Typed saved forwards of a host (from the hosts catalog).
    pub fn saved_forwards(&self, host_id: &str, cx: &App) -> Vec<SavedForward> {
        (self.saved_forwards)(host_id, cx)
    }
}
