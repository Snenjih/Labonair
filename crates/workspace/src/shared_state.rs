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
    pub(crate) ready: bool,
    pub(crate) release_started: bool,
    /// The startup claim's active tab is being read.
    pub(crate) bootstrapping: bool,
    /// A Space join/create/leave is running on the server.
    pub(crate) transition_pending: bool,
    pub(crate) pending_bootstrap: Option<BootstrapState>,
    pub(crate) pending_error: Option<String>,
    /// Notification offering `Retry` after the session server became unreachable.
    pub(crate) pending_join: Option<JoinState>,
    /// The background host's session list for the restore pass about to run
    /// (ADR 0006): fetched once, off the UI thread, by
    /// `apply_pending_shared_state`, read by every restored hosted pane and
    /// cleared afterwards. `None` = not fetched: panes replay.
    pub(crate) restore_alive: Option<Vec<labonair_terminal::BackgroundSession>>,
    pub(crate) restore_alive_inflight: bool,
    /// The SSH half of `restore_alive`, fetched by the same pass.
    pub(crate) restore_alive_ssh: Vec<labonair_terminal::HostedSshSession>,
    /// Which pane takes focus when the push of this window's own pane action
    /// (split, close, move) is applied, by tab.
    pub(crate) pane_focus_after_push: HashMap<u64, crate::pane_intents::PushFocus>,
    /// Commands waiting for their pane split to arrive in the server's push.
    pub(crate) awaited_pane_splits:
        HashMap<TabId, VecDeque<crate::pane_commands::AwaitedPaneSplit>>,
    /// A divider drag in this tab is in progress or just ended: its sizes are
    /// sent to the server when the pointer is released.
    pub(crate) resize_pending: Option<u64>,
}
