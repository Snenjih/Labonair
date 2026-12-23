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
use crate::tab_intents::{meta_only_change, tab_meta, IntentQueue, TabIntent};
use labonair_terminal::{SessionHandle, SessionId};

mod shared_workspace_move;

/// Delay between a local change and the capture or leaf state that publishes it.
const FLUSH_FAST: Duration = Duration::from_millis(300);
/// Same, for terminal activity (output, cwd), which notifies far more often.
const FLUSH_SLOW: Duration = Duration::from_secs(1);
/// How long a Space switch waits for an earlier commit and its push.
const TRANSITION_QUIET_TIMEOUT: Duration = Duration::from_secs(1);

/// Upper bound the quit/close path blocks on the final commit. On timeout the
/// app quits anyway; the server keeps the last state it was sent.
pub(crate) const QUIT_SYNC_TIMEOUT: Duration = Duration::from_millis(500);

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

/// What this window last sent to the server, until the server's pushes have
/// caught up. A push equal to it is the echo of this window's own change.
#[derive(Default)]
pub(crate) struct SentState {
    tabs: HashMap<TabId, StoredTab>,
    order: Option<Vec<TabId>>,
    name: Option<String>,
    identity: Option<serde_json::Value>,
}

impl SentState {
    fn record(local: &LocalSpace) -> Self {
        Self {
            tabs: local.tabs.iter().map(|t| (t.id, t.clone())).collect(),
            order: Some(local.tabs.iter().map(|t| t.id).collect()),
            name: Some(local.name.clone()),
            identity: Some(local.identity.clone()),
        }
    }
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

/// The open tabs of the held Space as they would be stored.
pub(crate) struct LocalSpace {
    name: String,
    identity: serde_json::Value,
    tabs: Vec<StoredTab>,
}

/// The changes that turn `base` into `local`.
fn plan_changes(base: &StoredSpace, local: &LocalSpace) -> Vec<WorkspaceChange> {
    let mut changes = Vec::new();
    let mut current_ids = base.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    for current in &base.tabs {
        if !local.tabs.iter().any(|tab| tab.id == current.id) {
            changes.push(WorkspaceChange::RemoveTab { tab_id: current.id });
            current_ids.retain(|id| *id != current.id);
        }
    }
    for wanted in &local.tabs {
        if base
            .tabs
            .iter()
            .any(|current| current.id == wanted.id && current != wanted)
        {
            changes.push(WorkspaceChange::UpdateTab {
                tab: wanted.clone(),
            });
        }
    }
    for (position, wanted) in local.tabs.iter().enumerate() {
        if !current_ids.contains(&wanted.id) {
            let position = position.min(current_ids.len());
            changes.push(WorkspaceChange::AddTab {
                tab: wanted.clone(),
                position: position as u32,
            });
            current_ids.insert(position, wanted.id);
        }
    }
    for (position, wanted) in local.tabs.iter().enumerate() {
        if current_ids.get(position) != Some(&wanted.id) {
            changes.push(WorkspaceChange::MoveTab {
                tab_id: wanted.id,
                position: position as u32,
            });
            if let Some(old) = current_ids.iter().position(|id| *id == wanted.id) {
                current_ids.remove(old);
            }
            current_ids.insert(position, wanted.id);
        }
    }
    if local.name != base.name {
        changes.push(WorkspaceChange::RenameSpace {
            name: local.name.clone(),
        });
    }
    if local.identity != base.identity {
        changes.push(WorkspaceChange::SetIdentity {
            identity: local.identity.clone(),
        });
    }
    changes
}

/// What applying a pushed Space does to one tab of this window.
#[derive(Debug, PartialEq, Eq)]
enum RemoteTabStep {
    Keep,
    Open,
    Replace,
    /// Only the tab's title or pin state changed: apply it in place.
    Meta,
    Close,
}

/// `base`: the tab as the last reconciled snapshot had it; `sent`: as this
/// window last sent it; `local`: as it is now; `remote`: as the server has it.
/// Only what the server changed relative to `base` (and is not this window's
/// own echo) is applied; local edits made meanwhile are kept and go out with
/// the next commit. `unopened`: the tab could not be restored before, so its
/// absence here is no close.
fn remote_tab_step(
    base: Option<&StoredTab>,
    sent: Option<&StoredTab>,
    local: Option<&StoredTab>,
    remote: Option<&StoredTab>,
    unopened: bool,
) -> RemoteTabStep {
    match (local, remote) {
        // Known before, gone now: closed elsewhere. Unknown: opened here
        // since, its commit is still on its way.
        (Some(_), None) if base.is_some() => RemoteTabStep::Close,
        // Unknown before: opened elsewhere. Known: closed here since.
        (None, Some(_)) if base.is_none() || unopened => RemoteTabStep::Open,
        (Some(local), Some(remote))
            if local != remote && base != Some(remote) && sent != Some(remote) =>
        {
            if base.is_some_and(|base| meta_only_change(&base.payload, &remote.payload)) {
                RemoteTabStep::Meta
            } else {
                RemoteTabStep::Replace
            }
        }
        _ => RemoteTabStep::Keep,
    }
}

/// The reconciliation of the open tabs with a pushed Space.
#[derive(Debug, Default, PartialEq, Eq)]
struct Reconcile {
    /// Open tabs the server no longer has.
    close: Vec<TabId>,
    /// Server tabs to restore, in server order; `true` replaces an open tab.
    restore: Vec<(TabId, bool)>,
    /// Open tabs whose title or pin state changed on the server.
    meta: Vec<TabId>,
    /// Replaced tabs that also had local edits which were not sent yet.
    edited: Vec<TabId>,
}

/// `local`: every open tab of the Space with its capture (`None` when it
/// cannot be captured, which replaces it).
fn reconcile(
    base: &StoredSpace,
    sent: &SentState,
    local: &[(TabId, Option<StoredTab>)],
    remote: &StoredSpace,
    unopened: &HashSet<TabId>,
) -> Reconcile {
    let base_tab = |id: TabId| base.tabs.iter().find(|tab| tab.id == id);
    let mut plan = Reconcile::default();
    for (id, captured) in local {
        if remote.tabs.iter().any(|stored| stored.id == *id) {
            continue;
        }
        if remote_tab_step(
            base_tab(*id),
            sent.tabs.get(id),
            captured.as_ref(),
            None,
            false,
        ) == RemoteTabStep::Close
        {
            plan.close.push(*id);
        }
    }
    for stored in &remote.tabs {
        let open = local.iter().find(|(id, _)| *id == stored.id);
        let step = match open {
            // A local tab that cannot be captured is replaced.
            Some((_, None)) => RemoteTabStep::Replace,
            _ => remote_tab_step(
                base_tab(stored.id),
                sent.tabs.get(&stored.id),
                open.and_then(|(_, captured)| captured.as_ref()),
                Some(stored),
                unopened.contains(&stored.id),
            ),
        };
        match step {
            RemoteTabStep::Keep => continue,
            RemoteTabStep::Meta => {
                plan.meta.push(stored.id);
                continue;
            }
            _ => {}
        }
        if let Some((_, Some(captured))) = open {
            if base_tab(stored.id) != Some(captured) {
                plan.edited.push(stored.id);
            }
        }
        plan.restore.push((stored.id, open.is_some()));
    }
    plan
}

fn summary_of(space: &StoredSpace) -> SpaceSummary {
    SpaceSummary {
        id: space.id,
        name: space.name.clone(),
        identity: space.identity.clone(),
        last_used_sequence: space.last_used_sequence,
        participant_count: space.participant_count,
        tab_count: space.tabs.len() as u32,
        revision: space.revision,
    }
}

/// Spaces whose saved tabs must be (re)read: known locally, not the held
/// Space, not cached at their current revision and not being read already.
fn stale_reads(
    summaries: &[SpaceSummary],
    held: Option<SpaceId>,
    known: impl Fn(SpaceId) -> bool,
    cache: &HashMap<SpaceId, u64>,
    inflight: &HashSet<SpaceId>,
) -> Vec<SpaceId> {
    summaries
        .iter()
        .filter(|s| Some(s.id) != held && known(s.id) && !inflight.contains(&s.id))
        .filter(|s| cache.get(&s.id) != Some(&s.revision))
        .map(|s| s.id)
        .collect()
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
                        if !self.shared.ready {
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
                if self.shared.ready
                    && (!self.shared.transition_pending || self.shared.sync.pending_move.is_some())
                {
                    self.shared.sync.pending_apply = true;
                }
            }
            Event::SpacesChanged => {
                if self.shared.ready && !self.shared.transition_pending {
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
        if self.shared.bootstrapping {
            return;
        }
        self.shared.bootstrapping = true;
        let data_dir = crate::WorkspaceDirs::data(cx);
        let read = cx
            .background_executor()
            .spawn(async move { read_active_tab(&data_dir, space) });
        cx.spawn(async move |this, cx| {
            let active_tab = read.await;
            let _ = this.update(cx, |this, cx| {
                this.shared.bootstrapping = false;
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
        self.shared.ready = true;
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
        if restores && self.shared.restore_alive.is_none() {
            self.prefetch_restore_sessions(cx);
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
        self.shared.restore_alive = None;
        self.shared.restore_alive_ssh.clear();
        self.pump_intents(cx);
    }

    /// Fetch the background host's sessions for the pending restore (ADR
    /// 0025). An error or timeout counts as "no live sessions": panes replay
    /// their scrollback, as when the host is not running.
    fn prefetch_restore_sessions(&mut self, cx: &mut gpui::Context<Self>) {
        if self.shared.restore_alive_inflight {
            return;
        }
        self.shared.restore_alive_inflight = true;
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
                this.shared.restore_alive_ssh = ssh;
                this.shared.restore_alive = Some(alive);
                this.shared.restore_alive_inflight = false;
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
        if !self.shared.ready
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
        if !self.shared.ready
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
            .filter(|_| self.shared.ready);
        let Some(held) = held else {
            // No session server: the Space only exists locally.
            for tab in self.tabs.update(cx, |s, cx| s.close_by_space(id, cx)) {
                self.retire_closed_tab(&tab, cx);
            }
            self.editor_diagnostics.remove(&id);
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
        if self.shared.release_started {
            return;
        }
        self.shared.release_started = true;
        let Some(handle) = self.server_workspace.read(cx).quit_handle() else {
            return;
        };
        let awaited = self.shared.sync.awaiting;
        let queued = self.shared.sync.queue.drain();
        let changes = match (self.shared.ready && !self.shared.transition_pending)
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
        let note = if self.shared.ready {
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
            self.editor_diagnostics.remove(&old_local_id);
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

fn merge_unopened_tabs(
    visible: &mut Vec<labonair_workspace_storage::StoredTab>,
    unopened: &[labonair_workspace_storage::StoredTab],
    base: &StoredSpace,
) {
    for tab in unopened {
        if visible.iter().any(|present| present.id == tab.id) {
            continue;
        }
        let Some(base_position) = base
            .tabs
            .iter()
            .position(|candidate| candidate.id == tab.id)
        else {
            visible.push(tab.clone());
            continue;
        };
        let previous = base.tabs[..base_position]
            .iter()
            .rev()
            .find_map(|candidate| {
                visible
                    .iter()
                    .position(|present| present.id == candidate.id)
            });
        let next = base.tabs[base_position + 1..].iter().find_map(|candidate| {
            visible
                .iter()
                .position(|present| present.id == candidate.id)
        });
        let position = previous
            .map(|position| position + 1)
            .or(next)
            .unwrap_or(visible.len());
        visible.insert(position, tab.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_workspace::{apply_batch, BatchOutcome};
    use labonair_workspace_storage::{ChangeBatch, CommittedChange};

    fn tab(payload: &str) -> StoredTab {
        StoredTab {
            id: TabId::new(),
            payload: serde_json::json!({"payload": payload}),
            scrollback_keys: Vec::new(),
        }
    }

    fn space(tabs: Vec<StoredTab>) -> StoredSpace {
        StoredSpace {
            id: SpaceId::new(),
            name: "Default".into(),
            identity: serde_json::json!({"kind":"standalone"}),
            revision: 1,
            last_used_sequence: 1,
            tabs,
            participant_count: 1,
        }
    }

    #[test]
    fn reads_only_other_known_spaces_whose_cache_is_stale() {
        let summary = |revision| SpaceSummary {
            id: SpaceId::new(),
            name: "s".into(),
            identity: serde_json::json!(null),
            last_used_sequence: 0,
            participant_count: 0,
            tab_count: 0,
            revision,
        };
        let (held, fresh, stale, busy, unknown) =
            (summary(1), summary(2), summary(3), summary(4), summary(5));
        let all = [
            held.clone(),
            fresh.clone(),
            stale.clone(),
            busy.clone(),
            unknown.clone(),
        ];
        let cache = HashMap::from([(fresh.id, 2), (stale.id, 2)]);
        let inflight = HashSet::from([busy.id]);
        let wanted = stale_reads(
            &all,
            Some(held.id),
            |id| id != unknown.id,
            &cache,
            &inflight,
        );
        assert_eq!(wanted, vec![stale.id]);
    }

    fn local_of(space: &StoredSpace, tabs: Vec<StoredTab>) -> LocalSpace {
        LocalSpace {
            name: space.name.clone(),
            identity: space.identity.clone(),
            tabs,
        }
    }

    /// What the server holds after committing `changes` on top of `base`,
    /// as the pushes deliver it.
    fn pushed(base: &StoredSpace, changes: Vec<WorkspaceChange>) -> StoredSpace {
        let committed: Vec<_> = changes
            .into_iter()
            .enumerate()
            .map(|(i, change)| CommittedChange {
                space_id: base.id,
                revision: base.revision + 1 + i as u64,
                change,
            })
            .collect();
        let batch = ChangeBatch {
            current_revision: committed.last().map_or(base.revision, |c| c.revision),
            requires_snapshot: false,
            changes: committed,
        };
        let mut remote = base.clone();
        assert_eq!(apply_batch(&mut remote, &batch), BatchOutcome::Applied);
        remote
    }

    fn captured(tabs: &[StoredTab]) -> Vec<(TabId, Option<StoredTab>)> {
        tabs.iter().map(|t| (t.id, Some(t.clone()))).collect()
    }

    #[test]
    fn planned_changes_turn_the_snapshot_into_the_open_tabs() {
        let (a, b, c) = (tab("a"), tab("b"), tab("c"));
        let base = space(vec![a.clone(), b.clone()]);
        let mut a2 = a.clone();
        a2.payload = serde_json::json!({"payload": "a2"});
        let d = tab("d");
        let mut local = local_of(&base, vec![d.clone(), a2.clone(), c.clone()]);
        local.name = "Renamed".into();
        let remote = pushed(&base, plan_changes(&base, &local));
        assert_eq!(remote.tabs, local.tabs);
        assert_eq!(remote.name, "Renamed");
        assert!(plan_changes(&remote, &local).is_empty());
    }

    #[test]
    fn a_local_action_comes_back_as_its_own_push_without_touching_tabs() {
        let (a, b) = (tab("a"), tab("b"));
        let base = space(vec![a.clone()]);
        let mut a2 = a.clone();
        a2.payload = serde_json::json!({"payload": "a2"});
        let local = local_of(&base, vec![a2.clone(), b.clone()]);
        let sent = SentState::record(&local);
        let remote = pushed(&base, plan_changes(&base, &local));
        let plan = reconcile(
            &base,
            &sent,
            &captured(&local.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan, Reconcile::default());
        let mut a3 = a2.clone();
        a3.payload = serde_json::json!({"payload": "a3"});
        let edited = [a3, b];
        let plan = reconcile(&base, &sent, &captured(&edited), &remote, &HashSet::new());
        assert_eq!(plan, Reconcile::default());
        let closed = local_of(&remote, vec![a2.clone()]);
        let sent = SentState::record(&closed);
        let after = pushed(&remote, plan_changes(&remote, &closed));
        let plan = reconcile(
            &remote,
            &sent,
            &captured(&closed.tabs),
            &after,
            &HashSet::new(),
        );
        assert_eq!(plan, Reconcile::default());
    }

    #[test]
    fn changes_from_another_client_open_replace_and_close_tabs() {
        let (a, b) = (tab("a"), tab("b"));
        let base = space(vec![a.clone(), b.clone()]);
        let none = SentState::default();
        let mut a2 = a.clone();
        a2.payload = serde_json::json!({"payload": "a2"});
        let c = tab("c");
        let remote = pushed(
            &base,
            vec![
                WorkspaceChange::UpdateTab { tab: a2.clone() },
                WorkspaceChange::RemoveTab { tab_id: b.id },
                WorkspaceChange::AddTab {
                    tab: c.clone(),
                    position: 1,
                },
            ],
        );
        let plan = reconcile(
            &base,
            &none,
            &captured(&base.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(
            plan,
            Reconcile {
                close: vec![b.id],
                restore: vec![(a.id, true), (c.id, false)],
                meta: Vec::new(),
                edited: Vec::new(),
            }
        );
        let mut edited = a.clone();
        edited.payload = serde_json::json!({"payload": "mine"});
        let plan = reconcile(
            &base,
            &none,
            &captured(&[edited, b.clone()]),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan.edited, vec![a.id]);
    }

    fn meta_tab(title: Option<&str>, pinned: bool, tree: u32) -> StoredTab {
        StoredTab {
            id: TabId::new(),
            payload: serde_json::json!({"title": title, "pinned": pinned, "tree": tree}),
            scrollback_keys: Vec::new(),
        }
    }

    /// Push-first actions: the open tabs still look like the old snapshot when
    /// the author's own push arrives, and the push alone changes them.
    #[test]
    fn the_authors_own_push_closes_renames_and_keeps_everything_else() {
        let (a, b) = (meta_tab(None, false, 1), meta_tab(None, false, 2));
        let base = space(vec![a.clone(), b.clone()]);
        let none = SentState::default();
        let remote = pushed(&base, vec![WorkspaceChange::RemoveTab { tab_id: b.id }]);
        let plan = reconcile(
            &base,
            &none,
            &captured(&base.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(
            plan,
            Reconcile {
                close: vec![b.id],
                ..Reconcile::default()
            }
        );
        let mut renamed = a.clone();
        renamed.payload = serde_json::json!({"title": "Build", "pinned": true, "tree": 1});
        let remote = pushed(&base, vec![WorkspaceChange::UpdateTab { tab: renamed }]);
        let mut live = a.clone();
        live.payload = serde_json::json!({"title": null, "pinned": false, "tree": 1, "cwd": "/x"});
        let plan = reconcile(
            &base,
            &none,
            &captured(&[live, b.clone()]),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(
            plan,
            Reconcile {
                meta: vec![a.id],
                ..Reconcile::default()
            }
        );
        let remote = pushed(
            &base,
            vec![WorkspaceChange::MoveTab {
                tab_id: b.id,
                position: 0,
            }],
        );
        let plan = reconcile(
            &base,
            &none,
            &captured(&base.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan, Reconcile::default());
        let c = meta_tab(None, false, 3);
        let remote = pushed(
            &base,
            vec![WorkspaceChange::AddTab {
                tab: c.clone(),
                position: 2,
            }],
        );
        let plan = reconcile(
            &base,
            &none,
            &captured(&base.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan.restore, vec![(c.id, false)]);
        let mut open = base.tabs.clone();
        open.push(c.clone());
        let plan = reconcile(&remote, &none, &captured(&open), &remote, &HashSet::new());
        assert_eq!(plan, Reconcile::default());
        let mut restructured = a.clone();
        restructured.payload = serde_json::json!({"title": null, "pinned": false, "tree": 9});
        let remote = pushed(
            &base,
            vec![WorkspaceChange::UpdateTab { tab: restructured }],
        );
        let plan = reconcile(
            &base,
            &none,
            &captured(&base.tabs),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan.restore, vec![(a.id, true)]);
        assert!(plan.meta.is_empty());
    }

    #[test]
    fn local_edits_that_the_server_has_not_seen_survive_a_push() {
        let (a, b) = (tab("a"), tab("b"));
        let base = space(vec![a.clone()]);
        let remote = pushed(
            &base,
            vec![WorkspaceChange::RenameSpace { name: "x".into() }],
        );
        let mut a2 = a.clone();
        a2.payload = serde_json::json!({"payload": "a2"});
        let plan = reconcile(
            &base,
            &SentState::default(),
            &captured(&[a2, b]),
            &remote,
            &HashSet::new(),
        );
        assert_eq!(plan, Reconcile::default());
    }

    #[test]
    fn remote_tab_steps() {
        use RemoteTabStep::*;
        let (old, new) = (tab("old"), tab("new"));
        let step = remote_tab_step;
        assert_eq!(step(None, None, Some(&old), None, false), Keep);
        assert_eq!(step(Some(&old), None, None, Some(&old), false), Keep);
        assert_eq!(step(Some(&old), None, Some(&new), Some(&old), false), Keep);
        assert_eq!(
            step(Some(&old), Some(&new), Some(&old), Some(&new), false),
            Keep
        );
        assert_eq!(step(Some(&old), None, Some(&old), None, false), Close);
        assert_eq!(step(None, None, None, Some(&new), false), Open);
        assert_eq!(
            step(Some(&old), None, Some(&old), Some(&new), false),
            Replace
        );
        assert_eq!(step(Some(&old), None, None, Some(&old), true), Open);
    }

    #[test]
    fn active_tab_round_trips_per_space() {
        let dir = std::env::temp_dir().join(format!("labonair-active-tab-{}", TabId::new()));
        std::fs::create_dir_all(dir.join("workspace")).unwrap();
        let (space, tab) = (SpaceId::new(), TabId::new());
        assert_eq!(read_active_tab(&dir, space), None);
        write_active_tab(&dir, space, tab);
        assert_eq!(read_active_tab(&dir, space), Some(tab));
        // Another Space must not pick up this Space's tab.
        assert_eq!(read_active_tab(&dir, SpaceId::new()), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn active_tab_of_two_spaces_does_not_collide() {
        let dir = std::env::temp_dir().join(format!("labonair-active-tab-{}", TabId::new()));
        std::fs::create_dir_all(dir.join("workspace")).unwrap();
        let (a, b, tab_a, tab_b) = (SpaceId::new(), SpaceId::new(), TabId::new(), TabId::new());
        write_active_tab(&dir, a, tab_a);
        write_active_tab(&dir, b, tab_b);
        assert_eq!(read_active_tab(&dir, a), Some(tab_a));
        assert_eq!(read_active_tab(&dir, b), Some(tab_b));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn run_bounded_returns_in_time_and_never_hangs() {
        assert_eq!(run_bounded(Duration::from_secs(2), || 7), Some(7));
        let slow = run_bounded(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_millis(500))
        });
        assert!(slow.is_none());
    }

    #[gpui::test]
    fn missing_settings_do_not_open_a_startup_terminal(cx: &mut gpui::TestAppContext) {
        assert!(!cx.update(|cx| startup_opens_terminal(cx)));
    }
}
