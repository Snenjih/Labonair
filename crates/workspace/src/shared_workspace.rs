// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace persistence and synchronization through the session server
//! (ADR 0007).
//!
//! The server is the only writer of Spaces and tabs. A local tab action
//! changes the open tabs; this module captures them as stored tab payloads,
//! sends the difference to the server as `WorkspaceChange`s
//! (`ServerWorkspace::apply_changes`) and reconciles the open tabs with every
//! `WorkspaceChanged` push, the author's own included. A push that equals what
//! this window sent is a no-op; one that differs (another window, the server)
//! opens, replaces, closes or reorders tabs through the same path.

use crate::pane_kind::PaneKind;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::Task;
use labonair_commands_core::CommandError;
use labonair_settings::Settings as _;
use labonair_terminal_host::client::ClientError;
use labonair_terminal_host::protocol::ErrorKind;
use labonair_workspace_storage::{
    SpaceId, SpaceSummary, StoredSpace, StoredTab, TabId, WorkspaceChange,
};

use crate::resume::AutoRunGate;
use crate::shared_state::RestoreAlive;
use crate::tab_intents::{tab_meta, IntentQueue, TabIntent};
use labonair_terminal::{SessionHandle, SessionId};

mod plan;
use plan::{
    merge_unopened_tabs, plan_changes, reconcile, stale_reads, summary_of, LocalSpace, SentState,
};
mod shared_workspace_move;

/// Delay between a local change and the capture or leaf state that publishes it.
const FLUSH_FAST: Duration = Duration::from_millis(300);
/// Same, for terminal activity (output, cwd), which notifies far more often.
const FLUSH_SLOW: Duration = Duration::from_secs(1);
/// How long a Space switch waits for an earlier commit and its push.
const TRANSITION_QUIET_TIMEOUT: Duration = Duration::from_secs(1);

/// Upper bound the quit/close path blocks on the final commit. On timeout the
/// app quits anyway; the server keeps the last state it was sent.
const QUIT_SYNC_TIMEOUT: Duration = Duration::from_millis(500);

/// Run `work` on a helper thread and wait at most `timeout` for it. `None` on
/// timeout; the thread then finishes on its own (never hangs the caller).
pub(crate) fn run_bounded<T: Send + 'static>(
    timeout: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(timeout).ok()
}

/// The tab that was active when the Space was last shown. A Space is leased to
/// one window at a time, so a file per Space cannot collide between windows:
/// `workspace/active-tab-<space id>` holds the tab id.
fn active_tab_file(data_dir: &std::path::Path, space: SpaceId) -> std::path::PathBuf {
    data_dir
        .join("workspace")
        .join(format!("active-tab-{space}"))
}

fn read_active_tab(data_dir: &std::path::Path, space: SpaceId) -> Option<TabId> {
    let text = std::fs::read_to_string(active_tab_file(data_dir, space)).ok()?;
    text.trim().parse().ok()
}

fn write_active_tab(data_dir: &std::path::Path, space: SpaceId, tab: TabId) {
    if let Err(error) = labonair_util::fs::atomic_write(
        &active_tab_file(data_dir, space),
        tab.to_string().as_bytes(),
        Some(0o600),
    ) {
        tracing::warn!(%error, "could not persist the active tab");
    }
}

/// Whether the startup tab setting asks for a terminal. Missing settings use
/// `StartupTab::default()` (`Empty`), the same default as the settings schema.
fn startup_opens_terminal(cx: &gpui::App) -> bool {
    use labonair_settings::content::general::StartupTab;
    labonair_settings::GeneralSettings::try_get(cx)
        .map(|settings| settings.default_startup_tab())
        .unwrap_or_default()
        == StartupTab::Terminal
}

/// What the startup claim needs beyond the server's snapshot.
pub(crate) struct BootstrapState {
    /// Active tab of the claimed Space at the last run, if it is known.
    pub active_tab: Option<TabId>,
}

pub(crate) struct JoinState {
    pub target_local_id: crate::spaces::SpaceId,
    pub space: StoredSpace,
    pub summaries: Vec<SpaceSummary>,
    pub rename_after_join: bool,
    /// Set when this transition removes a Space (ADR 0007).
    pub left: Option<LeftSpace>,
}

/// The Space a window removed; its tabs close under ADR 0008.
pub(crate) struct LeftSpace {
    pub local_id: crate::spaces::SpaceId,
}

/// How a window changes the Space it holds.
enum Transition {
    Join {
        space: SpaceId,
        rename_after_join: bool,
    },
    /// Create a Space and give it the local Space's name and identity.
    Create {
        name: String,
        identity: serde_json::Value,
    },
    /// Remove Space: claim another Space after the held one is gone.
    /// `delete_held` deletes the held Space first; it is `false` when another
    /// window already deleted it.
    Remove {
        local_id: crate::spaces::SpaceId,
        delete_held: bool,
    },
}

/// Synchronization state of the held Space.
#[derive(Default)]
pub(crate) struct SharedSync {
    /// Local state may differ from the last reconciled snapshot.
    pub dirty: std::cell::Cell<bool>,
    fast_scheduled: std::cell::Cell<bool>,
    slow_scheduled: std::cell::Cell<bool>,
    /// A commit is on its way to the server.
    inflight: bool,
    /// Revision of this window's last commit whose push has not arrived yet.
    awaiting: Option<u64>,
    sent: SentState,
    /// A push (or snapshot) waits to be reconciled with the open tabs.
    pub pending_apply: bool,
    persisted_active: Option<(SpaceId, TabId)>,
    /// Delivers the server's pushes to `ServerWorkspace`; dropping it stops them.
    pub push_task: Option<Task<()>>,
    /// Tab actions waiting to be sent, in order (ADR 0007 decision 3).
    pub(crate) queue: IntentQueue,
    /// The tab this window just created: its push activates it.
    pub(crate) pending_activation: Option<TabId>,
    /// Terminal sessions this window created for tabs whose push has not
    /// arrived yet, by scrollback key. The restored pane takes its session
    /// from here instead of attaching a second time.
    pub(crate) new_sessions: HashMap<String, (SessionId, SessionHandle)>,
    /// Focus the active tab once the push of a tab this window closed is applied.
    pub(crate) refocus: bool,
    /// Commands waiting for the push of the tab they added.
    pub(crate) created_tabs: Vec<crate::tab_commands::AwaitedTab>,
    /// Commands waiting for the server to create the Space they added.
    pub(crate) created_spaces: Vec<crate::space_commands::AwaitedSpace>,
    /// A cross-Space move waits for its source push before switching Spaces.
    pub(crate) pending_move: Option<crate::tab_commands::AwaitedMove>,
}

impl SharedSync {
    fn busy(&self) -> bool {
        self.inflight || self.awaiting.is_some()
    }
}

/// What an open tab follows of its stored pane tree: the tree as the server
/// last had it and the map between its ids (the identity every client shares)
/// and this window's pane ids.
#[derive(Default)]
pub(crate) struct TabPanes {
    pub map: labonair_layout::tree_sync::PaneIdMap,
    pub tree: labonair_layout::snapshot::SerializedTree,
    /// The last state this window saw of each leaf (see `LeafObserver`).
    pub observed: labonair_layout::tree_sync::LeafObserver,
}

impl crate::Workspace {
    /// Read the saved tabs of every other Space whose cached copy is out of
    /// date, in the background (`read_space` needs no lease).
    /// ponytail: reads on every catalog change instead of only while the
    /// popover or sidebar is visible; Spaces are few and reads are cheap.
    pub(crate) fn refresh_parked_tabs(&mut self, cx: &mut gpui::Context<Self>) {
        let (summaries, held) = {
            let server = self.server_workspace.read(cx);
            (server.spaces().to_vec(), server.space().map(|s| s.id))
        };
        let stale = {
            let spaces = self.spaces.read(cx);
            stale_reads(
                &summaries,
                held,
                |id| spaces.find_shared(id).is_some(),
                &self.shared.read_cache,
                &self.shared.reads_inflight,
            )
        };
        for id in stale {
            self.shared.reads_inflight.insert(id);
            let read = self
                .server_workspace
                .update(cx, |server, cx| server.read_space(id, cx));
            cx.spawn(async move |this, cx| {
                let result = read.await;
                let _ = this.update(cx, |this, cx| {
                    this.shared.reads_inflight.remove(&id);
                    match result {
                        Ok(space) => {
                            this.shared.read_cache.insert(id, space.revision);
                            this.spaces
                                .update(cx, |spaces, cx| spaces.set_stored_tabs(&[space], cx));
                            // The catalog may have moved on while reading.
                            this.refresh_parked_tabs(cx);
                        }
                        Err(error) => {
                            this.shared.read_cache.remove(&id);
                            tracing::debug!(%error, "reading another Space failed");
                        }
                    }
                });
            })
            .detach();
        }
    }

    /// Connect to the session server and claim the startup Space. The result
    /// arrives as `ServerWorkspaceEvent`s; a failure raises the "Session
    /// server unavailable" notification with `Retry`.
    pub fn connect_session_server(&mut self, cx: &mut gpui::Context<Self>) {
        use crate::server_workspace::ConnectionState;
        if matches!(
            self.server_workspace.read(cx).state(),
            ConnectionState::Starting | ConnectionState::Connected
        ) {
            return;
        }
        let restore = labonair_settings::GeneralSettings::try_get(cx)
            .map(|settings| settings.session_restore())
            .unwrap_or(false);
        let task = self
            .server_workspace
            .update(cx, |server, cx| server.connect(restore, cx));
        self.shared.sync.push_task = Some(task);
    }

    /// `Retry` on the "Session server unavailable" notification.
    pub(crate) fn retry_session_server(&mut self, cx: &mut gpui::Context<Self>) {
        self.connect_session_server(cx);
    }

    /// React to the server entity: a finished claim bootstraps the first
    /// Space, a failure is reported, pushes wait for the next render.
    pub(crate) fn on_server_event(
        &mut self,
        event: &crate::server_workspace::ServerWorkspaceEvent,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::server_workspace::{ConnectionState, ServerWorkspaceEvent as Event};
        match event {
            Event::ConnectionChanged => {
                self.shared.sync.inflight = false;
                self.shared.sync.awaiting = None;
                self.clear_intents(cx);
                match self.server_workspace.read(cx).state().clone() {
                    ConnectionState::Failed(reason) => self.shared.pending_error = Some(reason),
                    ConnectionState::Connected => {
                        if !self.shared.phase.is_ready() {
                            self.read_bootstrap(cx);
                        }
                    }
                    ConnectionState::Stopped | ConnectionState::Starting => {}
                }
            }
            Event::SpaceChanged { revision } => {
                self.shared.sync.queue.reloaded();
                if matches!(self.shared.sync.awaiting, Some(awaited) if *revision >= awaited) {
                    self.shared.sync.awaiting = None;
                }
                if self.shared.phase.is_ready()
                    && (!self.shared.transition_pending || self.shared.sync.pending_move.is_some())
                {
                    self.shared.sync.pending_apply = true;
                }
            }
            Event::SpacesChanged => {
                if self.shared.phase.is_ready() && !self.shared.transition_pending {
                    let summaries = self.server_workspace.read(cx).spaces().to_vec();
                    if self.redirect_from_deleted_space(&summaries, cx) {
                        cx.notify();
                        return;
                    }
                    self.spaces
                        .update(cx, |spaces, cx| spaces.sync_catalog(&summaries, cx));
                    self.shared
                        .read_cache
                        .retain(|id, _| summaries.iter().any(|s| s.id == *id));
                    self.refresh_parked_tabs(cx);
                }
            }
        }
        cx.notify();
    }

    /// The Space this window holds was deleted by another window: say so and
    /// claim another Space. Returns whether it was.
    fn redirect_from_deleted_space(
        &mut self,
        summaries: &[SpaceSummary],
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(held) = self.shared.base.as_ref().map(|base| base.id) else {
            return false;
        };
        if summaries.iter().any(|summary| summary.id == held) {
            return false;
        }
        let Some((local_id, name)) = self
            .spaces
            .read(cx)
            .find_shared(held)
            .map(|space| (space.id, space.name.clone()))
        else {
            return false;
        };
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                labonair_notifications::Notification::info(
                    "Space removed",
                    format!("\u{201c}{name}\u{201d} was deleted in another window."),
                )
                .source("workspace")
                .toast_for(Duration::from_secs(5)),
                cx,
            )
        });
        self.start_transition(
            None,
            Transition::Remove {
                local_id,
                delete_held: false,
            },
            "Could not move to another Space",
            cx,
        );
        true
    }

    /// Read the remembered active tab off the UI thread, then bootstrap.
    fn read_bootstrap(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(space) = self.server_workspace.read(cx).space().map(|s| s.id) else {
            return;
        };
        if !self.shared.phase.begin_reading_active_tab() {
            return;
        }
        let data_dir = crate::WorkspaceDirs::data(cx);
        let read = cx
            .background_executor()
            .spawn(async move { read_active_tab(&data_dir, space) });
        cx.spawn(async move |this, cx| {
            let active_tab = read.await;
            let _ = this.update(cx, |this, cx| {
                this.shared.phase.finish_reading_active_tab();
                this.shared.pending_bootstrap = Some(BootstrapState { active_tab });
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_shared_bootstrap(
        &mut self,
        state: BootstrapState,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let (Some(space), summaries) = ({
            let server = self.server_workspace.read(cx);
            (server.space().cloned(), server.spaces().to_vec())
        }) else {
            return;
        };
        let local_active = self.spaces.update(cx, |spaces, cx| {
            spaces.hydrate_shared(&summaries, space.id, cx)
        });
        let Some(local_active) = local_active else {
            self.shared.pending_error =
                Some("the claimed Space was missing from the catalog".into());
            return;
        };

        self.shared.base = Some(space.clone());
        self.shared.sync.sent = SentState::default();
        self.shared.phase.mark_ready();
        self.tabs
            .update(cx, |tabs, _| tabs.set_current_space(local_active));

        let restored = self.restore_shared_space_tabs(&space, window, cx);
        // Reopen the tab that was active last time; fall back to the first.
        let last_active = state.active_tab.and_then(|shared| {
            let tabs = self.tabs.read(cx);
            restored
                .iter()
                .copied()
                .find(|id| tabs.get(*id).is_some_and(|tab| tab.shared_id == shared))
        });
        if let Some(id) = last_active.or_else(|| restored.first().copied()) {
            self.select_tab(id, window, cx);
        } else if startup_opens_terminal(cx) {
            self.open_terminal_tab(window, cx);
        }

        self.apply_space_switch(local_active, cx);
        self.refresh_parked_tabs(cx);
        self.cleanup_scrollback(cx);
        self.sweep_unheld_sessions(window, cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    fn restore_shared_space_tabs(
        &mut self,
        space: &StoredSpace,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<u64> {
        let mut restored = Vec::with_capacity(space.tabs.len());
        let mut resume_gate = AutoRunGate::default();
        let mut unopened = Vec::new();
        for tab in &space.tabs {
            if let Some(id) = self.restore_shared_tab(tab, &mut resume_gate, window, cx) {
                restored.push(id);
            } else {
                unopened.push(tab.clone());
            }
        }
        self.remember_unopened_shared_tabs(space.id, unopened, cx);
        restored
    }

    fn remember_unopened_shared_tabs(
        &mut self,
        space_id: labonair_workspace_storage::SpaceId,
        tabs: Vec<labonair_workspace_storage::StoredTab>,
        cx: &mut gpui::Context<Self>,
    ) {
        let previous = self
            .shared
            .unopened_tabs
            .get(&space_id)
            .map(|rows| {
                rows.iter()
                    .map(|tab| tab.id)
                    .collect::<std::collections::HashSet<_>>()
            })
            .unwrap_or_default();
        let new_ids = tabs
            .iter()
            .map(|tab| tab.id)
            .filter(|id| !previous.contains(id))
            .collect::<Vec<_>>();
        if tabs.is_empty() {
            self.shared.unopened_tabs.remove(&space_id);
        } else {
            self.shared.unopened_tabs.insert(space_id, tabs);
        }
        if !new_ids.is_empty() {
            labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                center.push(
                    labonair_notifications::Notification::problem(&crate::problems::SOME_SHARED_TABS_COULD_NOT_BE_OPENED,
                        "Their saved state is preserved in the shared Space. Check that the required project files and SSH hosts are available, then rejoin the Space.",
                    )
                    .source("workspace")
                    .toast_for(Duration::from_secs(8)),
                    cx,
                );
            });
        }
    }

    pub(crate) fn apply_pending_shared_state(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Every restore pass below may attach hosted panes: fetch the host's
        // session list once, off the UI thread, and apply on the next frame.
        let restores = self.shared.pending_bootstrap.is_some()
            || self.shared.sync.pending_apply
            || self.shared.pending_join.is_some();
        if restores && !matches!(self.shared.restore_alive, RestoreAlive::Fetched { .. }) {
            if matches!(self.shared.restore_alive, RestoreAlive::NotFetched) {
                self.prefetch_restore_sessions(cx);
            }
            return;
        }
        if let Some(state) = self.shared.pending_bootstrap.take() {
            self.apply_shared_bootstrap(state, window, cx);
        }
        // A lost server is shown by the problem screens of the panes and, without
        // tabs, by the stopped screen (ADR 0007, ADR 0004); no toast.
        self.shared.pending_error = None;
        if let Some(join) = self.shared.pending_join.take() {
            self.apply_shared_join(join, window, cx);
        }
        if std::mem::take(&mut self.shared.sync.pending_apply) {
            self.apply_server_space(window, cx);
        }
        self.shared.restore_alive.clear();
        self.pump_intents(cx);
    }

    /// Fetch the background host's sessions for the pending restore (ADR
    /// 0006). An error or timeout counts as "no live sessions": panes replay
    /// their scrollback, as when the host is not running.
    fn prefetch_restore_sessions(&mut self, cx: &mut gpui::Context<Self>) {
        self.shared.restore_alive = RestoreAlive::Fetching;
        let control = crate::host_sessions::host_control(cx);
        cx.spawn(async move |this, cx| {
            let alive = control.list().await.unwrap_or_else(|error| {
                tracing::debug!(%error, "restore without live background sessions");
                Vec::new()
            });
            let ssh = control.list_ssh().await.unwrap_or_else(|error| {
                tracing::debug!(%error, "restore without live SSH sessions");
                Vec::new()
            });
            let _ = this.update(cx, |this, cx| {
                this.shared.restore_alive = RestoreAlive::fetched(alive, ssh);
                cx.notify();
            });
        })
        .detach();
    }

    /// The open tabs of the held Space as they would be stored, or `None`
    /// while no Space is held or the held one is not the visible one.
    ///
    /// With `shield` a leaf the server already has is captured with the
    /// server's state: leaf states travel as their own intents, so the
    /// capture differs from the snapshot by structure only. The final commit
    /// at quit captures the live states instead.
    fn capture_local_space(
        &mut self,
        base: &StoredSpace,
        shield: bool,
        cx: &gpui::App,
    ) -> Option<LocalSpace> {
        let active_local_id = self.spaces.read(cx).active_id();
        let active = self.spaces.read(cx).get(active_local_id)?.clone();
        if !active.loaded || active.shared_id != base.id {
            return None;
        }
        let tabs = self
            .tabs
            .read(cx)
            .tabs_in_space(active_local_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let mut stored_tabs = Vec::with_capacity(tabs.len());
        for tab in &tabs {
            if let Some(stored) = self.capture_shared_tab(tab, shield, cx) {
                stored_tabs.push(stored);
            }
        }
        if let Some(unopened) = self.shared.unopened_tabs.get(&active.shared_id) {
            merge_unopened_tabs(&mut stored_tabs, unopened, base);
        }
        let identity = serde_json::to_value(active.identity).ok()?;
        Some(LocalSpace {
            name: active.name,
            identity,
            tabs: stored_tabs,
        })
    }

    fn capture_shared_tab(
        &mut self,
        tab: &crate::tabs::Tab,
        shield: bool,
        cx: &gpui::App,
    ) -> Option<StoredTab> {
        let mut group = self.snapshot_tab(tab, cx)?;
        // Panes and axes this window created get the next free payload id.
        let sync = self.shared.panes.entry(tab.id).or_default();
        group.tree = labonair_layout::tree_sync::to_payload_tree(&group.tree, &mut sync.map);
        if shield {
            labonair_layout::tree_sync::keep_stored_states(&mut group.tree, &sync.tree);
        }
        crate::shared_session::stored_tab(tab.shared_id, &group)
    }

    /// `(shared Space, shared tab)` of the active tab, when it belongs to the
    /// held Space.
    fn active_shared_tab(&self, cx: &gpui::App) -> Option<(SpaceId, TabId)> {
        let held = self.shared.base.as_ref()?.id;
        let tab = self.tabs.read(cx).active()?;
        let space = self.spaces.read(cx).get(tab.space_id)?;
        (space.shared_id == held).then_some((held, tab.shared_id))
    }

    /// Persist the active tab of the held Space when it changed.
    fn persist_active_tab(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(active) = self.active_shared_tab(cx) else {
            return;
        };
        if self.shared.sync.persisted_active == Some(active) {
            return;
        }
        self.shared.sync.persisted_active = Some(active);
        let data_dir = crate::WorkspaceDirs::data(cx);
        cx.background_executor()
            .spawn(async move { write_active_tab(&data_dir, active.0, active.1) })
            .detach();
    }

    /// Mark the local state as changed: it is captured and committed to the
    /// server after a short delay, so the ids of new host sessions reach the
    /// server before an app killed right after start loses them.
    pub(crate) fn save_session_soon(&self, cx: &mut gpui::Context<Self>) {
        self.schedule_flush(false, cx);
    }

    /// [`Self::save_session_soon`] for high-frequency sources (terminal
    /// activity): the capture happens at most about once a second.
    pub(crate) fn save_session_lazily(&self, cx: &mut gpui::Context<Self>) {
        self.schedule_flush(true, cx);
    }

    fn schedule_flush(&self, slow: bool, cx: &mut gpui::Context<Self>) {
        self.shared.sync.dirty.set(true);
        let scheduled = if slow {
            &self.shared.sync.slow_scheduled
        } else {
            &self.shared.sync.fast_scheduled
        };
        if scheduled.replace(true) {
            return;
        }
        let delay = if slow { FLUSH_SLOW } else { FLUSH_FAST };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                let scheduled = if slow {
                    &this.shared.sync.slow_scheduled
                } else {
                    &this.shared.sync.fast_scheduled
                };
                scheduled.set(false);
                this.flush_shared(cx);
            });
        })
        .detach();
    }

    /// Capture the open tabs and commit what differs from the last reconciled
    /// snapshot. While a commit or a push is outstanding, or a reconciliation
    /// or Space change is pending, the work is kept for after it.
    fn flush_shared(&mut self, cx: &mut gpui::Context<Self>) {
        self.persist_active_tab(cx);
        if !self.shared.sync.dirty.get() {
            return;
        }
        if !self.shared.phase.is_ready()
            || self.shared.transition_pending
            || self.shared.pending_join.is_some()
            || self.shared.sync.busy()
            || self.shared.sync.pending_apply
            || !self.shared.sync.queue.is_empty()
        {
            // The event that ends the wait schedules the next flush.
            return;
        }
        self.shared.sync.dirty.set(false);
        // Leaf states go as intents; the structure follows once they are in.
        self.queue_leaf_states(cx);
        if !self.shared.sync.queue.is_empty() {
            self.shared.sync.dirty.set(true);
            self.pump_intents(cx);
            return;
        }
        let Some(task) = self.commit_local_changes(true, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_commit(result, cx));
        })
        .detach();
    }

    /// Queue the state of every leaf that changed in this window since it was
    /// last seen (an editor's file or cursor, a terminal's directory), as
    /// `SetLeafState` intents, one per leaf (a newer one replaces one that is
    /// still waiting).
    fn queue_leaf_states(&mut self, cx: &mut gpui::Context<Self>) {
        // (local tab, server tab, stored leaf, live state, differs from the server's)
        let mut seen: Vec<(u64, TabId, u64, serde_json::Value, bool)> = Vec::new();
        for tab_id in self.shared.panes.keys().copied().collect::<Vec<_>>() {
            let (Some(shared), Some(layout), Some(tab)) = (
                self.server_tab_id(tab_id, cx),
                self.layouts.get(&tab_id),
                self.tabs.read(cx).get(tab_id).cloned(),
            ) else {
                continue;
            };
            for pane in layout.leaves() {
                let (Some(stored), Some(live)) = (
                    self.stored_pane(tab_id, pane),
                    self.pane_state_for_session(&tab, pane, cx)
                        .and_then(|state| state.to_wire()),
                ) else {
                    continue;
                };
                let differs = self
                    .shared
                    .panes
                    .get(&tab_id)
                    .and_then(|sync| labonair_layout::tree_sync::leaf_of(&sync.tree, stored))
                    .is_some_and(|leaf| leaf.kind == live.kind && leaf.state != live.state);
                seen.push((tab_id, shared, stored, live.state, differs));
            }
        }
        for (tab_id, shared, stored, state, differs) in seen {
            let changed = self
                .shared
                .panes
                .get_mut(&tab_id)
                .is_some_and(|sync| sync.observed.changed(stored, &state));
            if changed && differs {
                self.shared.sync.queue.push(TabIntent::Pane {
                    tab: shared,
                    intent: labonair_layout::tree_intent::TreeIntent::SetLeafState {
                        pane: stored,
                        state,
                    },
                });
            }
        }
    }

    /// Send the difference between the open tabs and the last reconciled
    /// snapshot. `None` when there is nothing to send.
    fn commit_local_changes(
        &mut self,
        shield: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Task<Result<u64, ClientError>>> {
        let base = self.shared.base.clone()?;
        let local = self.capture_local_space(&base, shield, cx)?;
        let changes = plan_changes(&base, &local);
        if changes.is_empty() {
            return None;
        }
        self.shared.sync.sent = SentState::record(&local);
        self.shared.sync.inflight = true;
        Some(
            self.server_workspace
                .update(cx, |server, cx| server.apply_changes(changes, cx)),
        )
    }

    fn finish_commit(&mut self, result: Result<u64, ClientError>, cx: &mut gpui::Context<Self>) {
        self.shared.sync.inflight = false;
        let mut again = true;
        match result {
            Ok(revision) => {
                // The pushes up to `revision` are still on their way; the next
                // commit waits for them.
                let known = self
                    .server_workspace
                    .read(cx)
                    .space()
                    .map_or(0, |space| space.revision);
                self.shared.sync.awaiting = (known < revision).then_some(revision);
            }
            Err(error) => {
                self.shared.sync.sent = SentState::default();
                self.shared.sync.dirty.set(true);
                if matches!(
                    error,
                    ClientError::Workspace {
                        kind: ErrorKind::WorkspaceConflict,
                        ..
                    }
                ) {
                    // Another window committed first: reload the Space; the
                    // reconciliation then commits what is left.
                    self.server_workspace
                        .update(cx, |server, cx| server.resync(cx));
                } else {
                    // A dropped connection reports itself through
                    // `ConnectionChanged`; the next change tries again.
                    tracing::warn!(%error, "committing the Workspace to the session server failed");
                    again = false;
                }
            }
        }
        if again && !self.shared.sync.busy() && self.shared.sync.dirty.get() {
            self.save_session_soon(cx);
        }
        cx.notify();
    }

    /// The server's id of open tab `tab_id`, when the action must go through
    /// the server: this window holds the tab's Space, the server stores the
    /// tab and is reachable. `None` for tabs that exist only here (transient
    /// kinds, tabs not committed yet) and while the server is down, which are
    /// changed locally.
    pub(crate) fn server_tab_id(&self, tab_id: u64, cx: &gpui::App) -> Option<TabId> {
        use crate::server_workspace::ConnectionState;
        if !self.shared.phase.is_ready()
            || self.shared.transition_pending
            || self.server_workspace.read(cx).state() != &ConnectionState::Connected
        {
            return None;
        }
        let base = self.shared.base.as_ref()?;
        let tab = self.tabs.read(cx).get(tab_id)?;
        let space = self.spaces.read(cx).get(tab.space_id)?;
        (space.shared_id == base.id && base.tabs.iter().any(|stored| stored.id == tab.shared_id))
            .then_some(tab.shared_id)
    }

    /// Queue a tab action. It changes the open tabs only when the server's
    /// push of its commit arrives (ADR 0007 decision 3).
    pub(crate) fn submit_tab_intent(&mut self, intent: TabIntent, cx: &mut gpui::Context<Self>) {
        self.shared.sync.queue.push(intent);
        self.pump_intents(cx);
    }

    /// Drop the queued actions that were not sent (their Space or connection
    /// is gone). A terminal tab that will never appear takes its new session
    /// with it.
    fn clear_intents(&mut self, cx: &mut gpui::Context<Self>) {
        for intent in self.shared.sync.queue.drain() {
            self.discard_unsent_intent(&intent, cx);
        }
        self.fail_pending_move(CommandError::unavailable(
            "the Workspace changed before the tab move completed",
        ));
        self.fail_all_pane_splits("the Workspace changed before the pane split completed");
        self.shared.pane_focus_after_push.clear();
    }

    /// `intent` will never be applied: end the sessions created for it.
    fn discard_unsent_intent(&mut self, intent: &TabIntent, cx: &mut gpui::Context<Self>) {
        if let TabIntent::Add(tab) = intent {
            if self.shared.sync.pending_activation == Some(tab.id) {
                self.shared.sync.pending_activation = None;
            }
            self.fail_created_tab(
                tab.id,
                CommandError::failed("the tab could not be added to the Workspace"),
            );
        }
        for key in intent.new_session_keys() {
            let Some((session_id, handle)) = self.shared.sync.new_sessions.remove(&key) else {
                continue;
            };
            let host_session = handle.host_session_id();
            self.registry.close(session_id);
            let control = crate::host_sessions::host_control(cx);
            cx.spawn(async move |_, _| {
                if let Err(error) = control.kill(host_session).await {
                    tracing::warn!(%error, "could not end the session of a tab that was never added");
                }
            })
            .detach();
        }
    }

    fn report_intent_failure(
        &mut self,
        intent: &TabIntent,
        error: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.discard_unsent_intent(intent, cx);
        self.shared.pane_focus_after_push.clear();
        let what = match intent {
            TabIntent::Add(_) => "open the tab",
            TabIntent::Close(_) => "close the tab",
            TabIntent::Move { .. } => "move the tab",
            TabIntent::MoveToSpace { .. } => "move the tab",
            TabIntent::Rename { .. } => "rename the tab",
            TabIntent::Pin { .. } => "pin the tab",
            TabIntent::Pane { .. } => "change the panes",
        };
        labonair_notifications::notify_err::<()>(
            "Workspace",
            Err(format!("Could not {what}: {error}")),
            cx,
        );
    }
    /// Reconcile the open tabs with the server's snapshot of the held Space.
    fn apply_server_space(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let (Some(space), summaries) = ({
            let server = self.server_workspace.read(cx);
            (server.space().cloned(), server.spaces().to_vec())
        }) else {
            return;
        };
        let Some(base) = self.shared.base.clone() else {
            return;
        };
        if space.id != base.id {
            // The server moved this window to another Space (a reconnect).
            let local = self.spaces.update(cx, |spaces, cx| {
                spaces.upsert_shared_summary(&summary_of(&space), cx);
                spaces.find_shared(space.id).map(|s| s.id)
            });
            if let Some(target_local_id) = local {
                self.shared.pending_join = Some(JoinState {
                    target_local_id,
                    space,
                    summaries,
                    left: None,
                    rename_after_join: false,
                });
            }
            return;
        }
        self.apply_shared_space(base, space, window, cx);
        self.complete_pending_move_if_ready(cx);
        self.defer_project_trust_sync(cx);
        if !self.shared.sync.busy() {
            self.shared.sync.sent = SentState::default();
            if self.shared.sync.dirty.get() {
                self.save_session_soon(cx);
            }
        }
    }

    fn apply_shared_space(
        &mut self,
        base: StoredSpace,
        space: StoredSpace,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(local_space_id) = self
            .spaces
            .read(cx)
            .find_shared(space.id)
            .map(|space| space.id)
        else {
            return;
        };
        let active_stable_tab = self
            .tabs
            .read(cx)
            .active()
            .filter(|tab| tab.space_id == local_space_id)
            .map(|tab| tab.shared_id);
        let local_tabs = self
            .tabs
            .read(cx)
            .tabs_in_space(local_space_id)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let captured = local_tabs
            .iter()
            .map(|tab| (tab.shared_id, self.capture_shared_tab(tab, true, cx)))
            .collect::<Vec<_>>();
        let unopened: HashSet<TabId> = self
            .shared
            .unopened_tabs
            .get(&space.id)
            .into_iter()
            .flatten()
            .map(|tab| tab.id)
            .collect();
        let plan = reconcile(&base, &self.shared.sync.sent, &captured, &space, &unopened);

        for shared in &plan.close {
            let Some(local) = local_tabs.iter().find(|tab| tab.shared_id == *shared) else {
                continue;
            };
            self.fail_pane_split(
                *shared,
                CommandError::no_target("the tab closed before the pane split completed"),
            );
            if let Some(tab) = self.tabs.update(cx, |tabs, cx| tabs.close(local.id, cx)) {
                self.retire_closed_tab(&tab, cx);
            }
        }
        let mut resume_gate = AutoRunGate::default();
        let mut unopened = Vec::new();
        // Unsent local edits were overwritten by this push.
        let mut overwritten = false;
        for (shared, replace) in &plan.restore {
            let Some(stored) = space.tabs.iter().find(|tab| tab.id == *shared) else {
                continue;
            };
            if *replace {
                if let Some(local) = local_tabs.iter().find(|tab| tab.shared_id == *shared) {
                    // A changed pane tree is followed in place: unchanged
                    // panes keep their views.
                    if let Some(applied) =
                        self.apply_remote_tab(local.id, stored, &mut resume_gate, window, cx)
                    {
                        overwritten |= applied.lost_local;
                        self.apply_pane_split(
                            *shared,
                            local.id,
                            space.revision,
                            &applied.added,
                            cx,
                        );
                        continue;
                    }
                    self.fail_pane_split(
                        *shared,
                        CommandError::failed("the split pane could not be opened"),
                    );
                    overwritten |= plan.edited.contains(shared);
                    if let Some(tab) = self.tabs.update(cx, |tabs, cx| tabs.close(local.id, cx)) {
                        self.retire_tab(&tab, cx);
                    }
                }
            }
            self.tabs
                .update(cx, |tabs, _| tabs.set_current_space(local_space_id));
            if self
                .restore_shared_tab(stored, &mut resume_gate, window, cx)
                .is_none()
            {
                unopened.push(stored.clone());
            }
        }
        self.remember_unopened_shared_tabs(space.id, unopened, cx);
        // Every open tab now follows the tree the server has.
        for stored in &space.tabs {
            let Some(local) = self
                .tabs
                .read(cx)
                .tabs_in_space(local_space_id)
                .into_iter()
                .find(|tab| tab.shared_id == stored.id)
                .map(|tab| tab.id)
            else {
                continue;
            };
            if let (Some(group), Some(sync)) = (
                crate::shared_session::tab_group(stored),
                self.shared.panes.get_mut(&local),
            ) {
                sync.map.note_tree(&group.tree);
                let ids: HashSet<u64> = labonair_layout::tree_sync::tree_ids(&group.tree)
                    .into_iter()
                    .collect();
                sync.observed.retain(|id| ids.contains(&id));
                sync.tree = group.tree;
            }
        }
        for shared in &plan.meta {
            let (Some(local), Some(stored)) = (
                local_tabs.iter().find(|tab| tab.shared_id == *shared),
                space.tabs.iter().find(|tab| tab.id == *shared),
            ) else {
                continue;
            };
            let meta = tab_meta(&stored.payload);
            self.tabs.update(cx, |tabs, cx| {
                // Only terminal tabs keep a stored title.
                if local.kind == PaneKind::Terminal {
                    tabs.set_custom_title(local.id, meta.title.clone(), cx);
                }
                tabs.set_pinned(local.id, meta.pinned, cx);
            });
        }
        let order = space.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
        let base_order = base.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
        if order != base_order && self.shared.sync.sent.order.as_ref() != Some(&order) {
            self.tabs.update(cx, |tabs, cx| {
                tabs.reorder_shared_space(local_space_id, &order, cx)
            });
        }

        // Name and identity follow the server unless the change is this
        // window's own echo.
        let sent = &self.shared.sync.sent;
        let local_space = self.spaces.read(cx).get(local_space_id).cloned();
        let local_identity = local_space
            .as_ref()
            .and_then(|space| serde_json::to_value(&space.identity).ok());
        let mut summary = summary_of(&space);
        if space.name == base.name || sent.name.as_ref() == Some(&space.name) {
            if let Some(local) = &local_space {
                summary.name = local.name.clone();
            }
        }
        if space.identity == base.identity || sent.identity.as_ref() == Some(&space.identity) {
            if let Some(identity) = local_identity {
                summary.identity = identity;
            }
        }
        self.spaces.update(cx, |spaces, cx| {
            spaces.set_shared_loaded(space.id, true, space.participant_count, cx);
            spaces.update_shared_summary(&summary, cx);
        });

        let restored_active = active_stable_tab.and_then(|shared_id| {
            self.tabs
                .read(cx)
                .tabs_in_space(local_space_id)
                .into_iter()
                .find(|tab| tab.shared_id == shared_id)
                .map(|tab| tab.id)
        });
        if let Some(tab_id) = restored_active {
            self.tabs.update(cx, |tabs, cx| tabs.set_active(tab_id, cx));
        }
        // The tab this window just created becomes the active one.
        if let Some(created) = self.shared.sync.pending_activation {
            let local = self
                .tabs
                .read(cx)
                .tabs_in_space(local_space_id)
                .into_iter()
                .find(|tab| tab.shared_id == created)
                .map(|tab| tab.id);
            if let Some(tab_id) = local {
                self.shared.sync.pending_activation = None;
                self.shared.sync.refocus = true;
                self.tabs.update(cx, |tabs, cx| tabs.set_active(tab_id, cx));
            }
        }
        if self.spaces.read(cx).active_id() == local_space_id {
            self.apply_space_switch(local_space_id, cx);
            if std::mem::take(&mut self.shared.sync.refocus) {
                self.focus_active(window, cx);
            }
        }

        let tab_removed = space.tabs.len() < base.tabs.len();
        self.shared.base = Some(space);
        if overwritten {
            labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                center.push(
                    labonair_notifications::Notification::problem(&crate::problems::WORKSPACE_CHANGED_ELSEWHERE,
                        "A concurrent edit touched the same tab or ordering. The latest shared state was loaded; repeat the local change if needed.",
                    )
                    .source("workspace")
                    .toast_for(Duration::from_secs(8)),
                    cx,
                );
            });
        }
        if tab_removed {
            self.cleanup_scrollback(cx);
        }
        self.resolve_created_tabs(cx);
        cx.notify();
    }

    /// Change the held Space: publish the open tabs, run the transition on the
    /// server, then hand the new Space to `apply_shared_join` at the next
    /// render. Tabs of the Space being left are torn down there.
    fn start_transition(
        &mut self,
        target_local_id: Option<crate::spaces::SpaceId>,
        transition: Transition,
        failure: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.shared.pending_join.is_some() || self.shared.transition_pending {
            if let Some(target) = target_local_id {
                self.fail_created_space(
                    target,
                    CommandError::unavailable("another Space change is still in progress"),
                );
            }
            return;
        }
        self.shared.transition_pending = true;
        let server = self.server_workspace.clone();
        cx.spawn(async move |this, cx| {
            let outcome: Result<JoinState, String> = async {
                // Let an earlier commit and its push finish, then publish the
                // last edits of the Space being left.
                let mut waited = Duration::ZERO;
                while waited < TRANSITION_QUIET_TIMEOUT
                    && this
                        .update(cx, |this, _| {
                            this.shared.sync.busy()
                                || this.shared.sync.pending_move.is_some()
                        })
                        .map_err(|e| e.to_string())?
                {
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                    waited += Duration::from_millis(20);
                }
                let move_pending = this
                    .update(cx, |this, _| this.shared.sync.pending_move.is_some())
                    .map_err(|e| e.to_string())?;
                if move_pending {
                    return Err("a tab move is still in progress".into());
                }
                // Actions still queued belong to the Space being left.
                this.update(cx, |this, cx| this.clear_intents(cx))
                    .map_err(|e| e.to_string())?;
                let commit = this
                    .update(cx, |this, cx| this.commit_local_changes(false, cx))
                    .map_err(|e| e.to_string())?;
                if let Some(commit) = commit {
                    let result = commit.await;
                    this.update(cx, |this, _| this.shared.sync.inflight = false)
                        .map_err(|e| e.to_string())?;
                    if let Err(error) = result {
                        tracing::warn!(%error, "the last edits were not committed before leaving the Space");
                    }
                }
                let (local, left, rename_after_join) = match transition {
                    Transition::Join {
                        space,
                        rename_after_join,
                    } => {
                        server
                            .update(cx, |server, cx| server.join_space(space, cx))
                            .map_err(|e| e.to_string())?
                            .await?;
                        (target_local_id, None, rename_after_join)
                    }
                    Transition::Create { name, identity } => {
                        server
                            .update(cx, |server, cx| server.create_space(cx))
                            .map_err(|e| e.to_string())?
                            .await?;
                        let created = server
                            .read_with(cx, |server, _| server.space().cloned())
                            .map_err(|e| e.to_string())?
                            .ok_or("the server did not return the new Space")?;
                        let mut changes = Vec::new();
                        if created.name != name {
                            changes.push(WorkspaceChange::RenameSpace { name });
                        }
                        if created.identity != identity {
                            changes.push(WorkspaceChange::SetIdentity { identity });
                        }
                        if !changes.is_empty() {
                            server
                                .update(cx, |server, cx| server.apply_changes(changes, cx))
                                .map_err(|e| e.to_string())?
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        (target_local_id, None, false)
                    }
                    Transition::Remove {
                        local_id,
                        delete_held,
                    } => {
                        if delete_held {
                            let held = server
                                .read_with(cx, |server, _| server.space().map(|s| s.id))
                                .map_err(|e| e.to_string())?
                                .ok_or("the server holds no Space for this window")?;
                            server
                                .update(cx, |server, cx| server.delete_space(held, cx))
                                .map_err(|e| e.to_string())?
                                .await?;
                        }
                        server
                            .update(cx, |server, cx| server.claim_startup(cx))
                            .map_err(|e| e.to_string())?
                            .await?;
                        (None, Some(LeftSpace { local_id }), false)
                    }
                };
                server
                    .update(cx, |server, cx| server.list_spaces(cx))
                    .map_err(|e| e.to_string())?
                    .await?;
                let (space, summaries) = server
                    .read_with(cx, |server, _| {
                        (server.space().cloned(), server.spaces().to_vec())
                    })
                    .map_err(|e| e.to_string())?;
                let space = space.ok_or("the server holds no Space for this window")?;
                this.update(cx, |this, cx| {
                    let target = match local {
                        Some(target) => {
                            // A Space created here takes the server's identity.
                            this.spaces
                                .update(cx, |s, cx| s.rebind_shared(target, space.id, cx));
                            target
                        }
                        None => {
                            this.spaces
                                .update(cx, |s, cx| s.upsert_shared_summary(&summary_of(&space), cx));
                            this.spaces
                                .read(cx)
                                .find_shared(space.id)
                                .map(|s| s.id)
                                .ok_or("the claimed Space is not in the catalog")?
                        }
                    };
                    Ok(JoinState {
                        target_local_id: target,
                        space,
                        summaries,
                        left,
                        rename_after_join,
                    })
                })
                .map_err(|e| e.to_string())?
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.shared.transition_pending = false;
                this.save_session_soon(cx);
                match outcome {
                    Ok(join) => this.shared.pending_join = Some(join),
                    Err(error) => {
                        if let Some(target) = target_local_id {
                            this.fail_created_space(
                                target,
                                CommandError::failed(format!("{failure}: {error}")),
                            );
                        }
                        labonair_notifications::notify_err::<()>(
                            "Space",
                            Err(format!("{failure}: {error}")),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn request_shared_space_join(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.request_shared_space_join_with_rename(target_local_id, false, cx);
    }

    pub(crate) fn request_shared_space_rename(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.request_shared_space_join_with_rename(target_local_id, true, cx);
    }

    fn request_shared_space_join_with_rename(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        rename_after_join: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target) = self
            .spaces
            .read(cx)
            .get(target_local_id)
            .map(|space| space.shared_id)
        else {
            return;
        };
        self.start_transition(
            Some(target_local_id),
            Transition::Join {
                space: target,
                rename_after_join,
            },
            "Could not join the selected Workspace Space",
            cx,
        );
    }

    pub(crate) fn request_shared_space_create(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target_space) = self.spaces.read(cx).get(target_local_id).cloned() else {
            return;
        };
        let identity = serde_json::to_value(target_space.identity).unwrap_or_default();
        self.start_transition(
            Some(target_local_id),
            Transition::Create {
                name: target_space.name,
                identity,
            },
            "Could not create the selected Workspace Space",
            cx,
        );
    }

    /// Delete a Space this window has not joined (ADR 0007).
    fn delete_unjoined_space(
        &mut self,
        id: crate::spaces::SpaceId,
        shared_id: SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        let task = self
            .server_workspace
            .update(cx, |server, cx| server.delete_space(shared_id, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    this.shared.read_cache.remove(&shared_id);
                    this.spaces.update(cx, |s, cx| {
                        s.close(id, cx);
                    });
                }
                labonair_notifications::notify_err("Remove Space", result, cx);
            });
        })
        .detach();
    }

    /// Last step of Remove Space, after the confirmations (ADR 0007): delete
    /// the Space for everyone.
    pub(crate) fn finish_close_space(
        &mut self,
        id: crate::spaces::SpaceId,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(space) = self.spaces.read(cx).get(id).cloned() else {
            return;
        };
        let held = self
            .shared
            .base
            .as_ref()
            .map(|base| base.id)
            .filter(|_| self.shared.phase.is_ready());
        let Some(held) = held else {
            // No session server: the Space only exists locally.
            for tab in self.tabs.update(cx, |s, cx| s.close_by_space(id, cx)) {
                self.retire_closed_tab(&tab, cx);
            }
            self.editor_services.diagnostics.remove(&id);
            self.spaces.update(cx, |s, cx| {
                s.close(id, cx);
            });
            let next = self.spaces.read(cx).spaces().first().map(|s| s.id);
            match next {
                Some(next) => self.apply_space_switch(next, cx),
                None => {
                    self.create_space_standalone(cx);
                }
            }
            self.focus_active(window, cx);
            return;
        };
        if self.shared.pending_join.is_some() || self.shared.transition_pending {
            labonair_notifications::notify_err::<()>(
                "Remove Space",
                Err("Another Space change is in progress. Try again in a moment.".into()),
                cx,
            );
            return;
        }
        if space.loaded && space.shared_id == held {
            self.start_transition(
                None,
                Transition::Remove {
                    local_id: id,
                    delete_held: true,
                },
                "Could not remove the Space",
                cx,
            );
        } else {
            self.delete_unjoined_space(id, space.shared_id, cx);
        }
    }

    /// Final commit and close of the server connection for window close and
    /// quit. Blocks the caller for at most `QUIT_SYNC_TIMEOUT` so the last
    /// edits are committed and the lease is released (the server keeps the
    /// Space when restore is on) before the process exits; on timeout it logs
    /// and continues (quit never hangs).
    pub fn close_session_server(&mut self, cx: &mut gpui::Context<Self>) {
        if self.shared.phase.is_releasing() {
            return;
        }
        self.shared.phase.begin_release();
        let Some(handle) = self.server_workspace.read(cx).quit_handle() else {
            return;
        };
        let awaited = self.shared.sync.awaiting;
        let queued = self.shared.sync.queue.drain();
        let changes = match (self.shared.phase.is_ready() && !self.shared.transition_pending)
            .then(|| self.shared.base.clone())
            .flatten()
        {
            Some(base) => {
                let mut changes = self
                    .capture_local_space(&base, false, cx)
                    .map(|local| plan_changes(&base, &local))
                    .unwrap_or_default();
                // Actions that were not sent yet, resolved on top of what the
                // changes above produce.
                let mut after = base.clone();
                for change in &changes {
                    crate::server_workspace::apply_change_in_place(&mut after, change);
                }
                for intent in queued {
                    let resolved = intent.resolve(&after);
                    for change in &resolved {
                        crate::server_workspace::apply_change_in_place(&mut after, change);
                    }
                    changes.extend(resolved);
                }
                changes
            }
            None => Vec::new(),
        };
        let active = self.active_shared_tab(cx);
        let data_dir = crate::WorkspaceDirs::data(cx);
        let done = run_bounded(QUIT_SYNC_TIMEOUT, move || {
            if let Some((space, tab)) = active {
                write_active_tab(&data_dir, space, tab);
            }
            handle.at_least(awaited.unwrap_or(0)).finish(changes);
        });
        if done.is_none() {
            tracing::warn!(
                timeout_ms = QUIT_SYNC_TIMEOUT.as_millis() as u64,
                "final Workspace commit timed out; the server keeps the last state it received"
            );
        }
    }

    /// `Session: Save Now`: capture the open tabs now instead of waiting for
    /// a change.
    pub(crate) fn save_session_now(&mut self, cx: &mut gpui::Context<Self>) {
        let note = if self.shared.phase.is_ready() {
            self.save_session_soon(cx);
            labonair_notifications::Notification::info("Session", "Saving the open tabs\u{2026}")
        } else {
            labonair_notifications::Notification::problem(
                &crate::problems::SESSION_NOT_SAVED,
                "The session server is not connected yet.",
            )
        };
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                note.source("workspace")
                    .dedupe_key("workspace.session-save-now")
                    .toast_for(Duration::from_secs(3)),
                cx,
            )
        });
    }

    fn apply_shared_join(
        &mut self,
        join: JoinState,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let old_local_id = join
            .left
            .as_ref()
            .map_or_else(|| self.spaces.read(cx).active_id(), |left| left.local_id);
        let old_shared = self.spaces.read(cx).get(old_local_id).map(|s| s.shared_id);
        for tab in self
            .tabs
            .update(cx, |tabs, cx| tabs.close_by_space(old_local_id, cx))
        {
            self.retire_closed_tab(&tab, cx);
        }
        if join.left.is_some() {
            self.editor_services.diagnostics.remove(&old_local_id);
            if let Some(shared) = old_shared {
                self.shared.unopened_tabs.remove(&shared);
            }
        }
        if let Some(old) = self.spaces.read(cx).get(old_local_id).cloned() {
            self.spaces.update(cx, |spaces, cx| {
                spaces.set_shared_loaded(
                    old.shared_id,
                    false,
                    old.participants.saturating_sub(1),
                    cx,
                )
            });
        }

        // The server's snapshot may have moved on since the transition ended.
        let space = self
            .server_workspace
            .read(cx)
            .space()
            .filter(|space| space.id == join.space.id)
            .cloned()
            .unwrap_or(join.space);
        self.spaces
            .update(cx, |spaces, cx| spaces.sync_catalog(&join.summaries, cx));
        self.shared.base = Some(space.clone());
        self.shared.sync.sent = SentState::default();
        self.shared.sync.awaiting = None;
        // Actions on tabs of the Space that was left do not apply to this one.
        self.clear_intents(cx);
        self.resolve_created_space(join.target_local_id, cx);
        self.tabs
            .update(cx, |tabs, _| tabs.set_current_space(join.target_local_id));
        self.spaces.update(cx, |spaces, cx| {
            spaces.set_shared_loaded(space.id, true, space.participant_count, cx);
            spaces.update_shared_summary(&summary_of(&space), cx);
        });
        let restored = self.restore_shared_space_tabs(&space, window, cx);
        if let Some(id) = restored.first().copied() {
            self.select_tab(id, window, cx);
        }
        self.apply_space_switch(join.target_local_id, cx);
        self.refresh_parked_tabs(cx);
        if let Some(wanted) = self.shared.pending_tab.take() {
            let id = self
                .tabs
                .read(cx)
                .tabs_in_space(join.target_local_id)
                .into_iter()
                .find(|tab| tab.shared_id == wanted)
                .map(|tab| tab.id);
            if let Some(id) = id {
                self.select_tab(id, window, cx);
            }
        }
        self.sweep_unheld_sessions(window, cx);
        self.save_session_soon(cx);
        if join.rename_after_join {
            self.rename_space(join.target_local_id, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
