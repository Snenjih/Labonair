// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `SharedState` — this window's reconciliation state with the session
//! server's Workspace API (ADR 0007) and the restore pass that follows it
//! (ADR 0023).
//!
//! The behavior lives in [`crate::shared_workspace`]; this struct is the one
//! place its state is held.

use std::collections::{HashMap, HashSet, VecDeque};

use labonair_workspace_storage::{SpaceId, StoredSpace, StoredTab, TabId};

use crate::shared_workspace::{BootstrapState, JoinState, SharedSync, TabPanes};

/// Where this window stands in its session-server lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// No Space is held yet; `reading_active_tab` is set while the startup
    /// claim's remembered active tab is being read.
    Starting {
        reading_active_tab: bool,
    },
    Ready,
    /// The final commit has begun; `was_ready` records whether a Space was held.
    Releasing {
        was_ready: bool,
    },
}

impl Default for Phase {
    fn default() -> Self {
        Self::Starting {
            reading_active_tab: false,
        }
    }
}

impl Phase {
    /// A Space is held (and stays held while the window releases).
    pub(crate) fn is_ready(self) -> bool {
        matches!(self, Self::Ready | Self::Releasing { was_ready: true })
    }

    pub(crate) fn is_releasing(self) -> bool {
        matches!(self, Self::Releasing { .. })
    }

    pub(crate) fn mark_ready(&mut self) {
        *self = match *self {
            Self::Starting { .. } | Self::Ready => Self::Ready,
            Self::Releasing { .. } => Self::Releasing { was_ready: true },
        };
    }

    pub(crate) fn begin_release(&mut self) {
        if !self.is_releasing() {
            *self = Self::Releasing {
                was_ready: self.is_ready(),
            };
        }
    }

    /// Claims the startup read of the active tab; `false` when one is already
    /// running.
    pub(crate) fn begin_reading_active_tab(&mut self) -> bool {
        match self {
            Self::Starting {
                reading_active_tab: reading @ false,
            } => {
                *reading = true;
                true
            }
            Self::Starting { .. } => false,
            Self::Ready => true,
            Self::Releasing { .. } => false,
        }
    }

    pub(crate) fn finish_reading_active_tab(&mut self) {
        if let Self::Starting { reading_active_tab } = self {
            *reading_active_tab = false;
        }
    }
}

/// The background host's session lists for one restore pass, fetched once off
/// the UI thread by `apply_pending_shared_state`, read by every restored hosted
/// pane and cleared afterwards. Until fetched, panes replay their scrollback.
#[derive(Default)]
pub(crate) enum RestoreAlive {
    #[default]
    NotFetched,
    Fetching,
    Fetched {
        background: Vec<labonair_terminal::BackgroundSession>,
        ssh: Vec<labonair_terminal::HostedSshSession>,
    },
}

impl RestoreAlive {
    pub(crate) fn fetched(
        background: Vec<labonair_terminal::BackgroundSession>,
        ssh: Vec<labonair_terminal::HostedSshSession>,
    ) -> Self {
        Self::Fetched { background, ssh }
    }

    pub(crate) fn background(&self) -> &[labonair_terminal::BackgroundSession] {
        match self {
            Self::Fetched { background, .. } => background,
            Self::NotFetched | Self::Fetching => &[],
        }
    }

    pub(crate) fn ssh(&self) -> &[labonair_terminal::HostedSshSession] {
        match self {
            Self::Fetched { ssh, .. } => ssh,
            Self::NotFetched | Self::Fetching => &[],
        }
    }

    pub(crate) fn is_fetched(&self) -> bool {
        matches!(self, Self::Fetched { .. })
    }

    /// Ends the restore pass; a fetch still running keeps running.
    pub(crate) fn clear(&mut self) {
        if self.is_fetched() {
            *self = Self::NotFetched;
        }
    }
}

#[derive(Default)]
pub(crate) struct SharedState {
    /// The held Space as of the last reconciliation with the server.
    pub(crate) base: Option<StoredSpace>,
    pub(crate) sync: SharedSync,
    /// Per open tab: the stored pane tree it follows and the map between its
    /// payload ids and this window's pane ids.
    pub(crate) panes: HashMap<u64, TabPanes>,
    /// Saved tab to activate once the pending Space join lands.
    pub(crate) pending_tab: Option<TabId>,
    pub(crate) unopened_tabs: HashMap<SpaceId, Vec<StoredTab>>,
    /// Revision of each other Space's saved tabs last read from the server.
    pub(crate) read_cache: HashMap<SpaceId, u64>,
    pub(crate) reads_inflight: HashSet<SpaceId>,
    pub(crate) phase: Phase,
    /// A Space join/create/leave is running on the server.
    pub(crate) transition_pending: bool,
    pub(crate) pending_bootstrap: Option<BootstrapState>,
    pub(crate) pending_error: Option<String>,
    /// Notification offering `Retry` after the session server became unreachable.
    pub(crate) pending_join: Option<JoinState>,
    /// The background host's session lists for the restore pass about to run
    /// (ADR 0006).
    pub(crate) restore_alive: RestoreAlive,
    /// Which pane takes focus when the push of this window's own pane action
    /// (split, close, move) is applied, by tab.
    pub(crate) pane_focus_after_push: HashMap<u64, crate::pane_intents::PushFocus>,
    /// Commands waiting for their pane split to arrive in the server's push.
    pub(crate) awaited_pane_splits: HashMap<TabId, VecDeque<crate::pane_split::AwaitedPaneSplit>>,
    /// A divider drag in this tab is in progress or just ended: its sizes are
    /// sent to the server when the pointer is released.
    pub(crate) resize_pending: Option<u64>,
}
