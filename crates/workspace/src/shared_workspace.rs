// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Multi-process Workspace bootstrap and revision synchronization.
//!
//! SQLite and legacy-file I/O run on GPUI's background executor. The owner
//! converts the existing session format here, then passes only stable typed
//! Workspace data across the UI boundary.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use labonair_settings::Settings as _;
use labonair_workspace_storage::{
    ImportedSpace, LeaveOutcome, Probe, SpaceId, SpaceSummary, StoredSpace, StoredTab, TabId,
    WorkspaceChange, WorkspaceInstanceId, WorkspaceLease, WorkspaceStorage,
};

use crate::resume::AutoRunGate;
use crate::session_lifecycle::{space_close_action, SpaceCloseAction};
use crate::shared_session::SharedTabPayload;

const LEASE_TTL: Duration = Duration::from_secs(15);
const SYNC_INTERVAL: Duration = Duration::from_millis(200);
const LEASE_RENEW_INTERVAL: Duration = Duration::from_secs(5);
/// Upper bound of the poll delay while synchronization keeps failing.
const SYNC_ERROR_MAX_DELAY: Duration = Duration::from_secs(5);
/// After the first occurrence, a repeated identical error is logged every Nth time.
const SYNC_ERROR_LOG_EVERY: u32 = 50;

/// Upper bound the quit/close path blocks on the final sync + lease release.
/// On timeout the app quits anyway (the lease then expires after `LEASE_TTL`).
pub(crate) const QUIT_SYNC_TIMEOUT: Duration = Duration::from_millis(500);
/// Local state is captured at least this often even without a dirty marker.
const CAPTURE_FALLBACK_INTERVAL: Duration = Duration::from_secs(1);
/// Notification action that explicitly re-joins a Space another window took over.
pub(crate) const RETRY_ACTION: &str = "workspace.shared-retry";
pub(crate) const REJOIN_ACTION: &str = "workspace.space-rejoin";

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

/// A full load (`load_space` + catalog) is needed only when the cheap probe
/// differs from the last one that was fully loaded.
fn needs_full_load(probe: &Probe, last: Option<&Probe>) -> bool {
    last != Some(probe)
}

/// Poll delay after `consecutive_errors` failed syncs: doubles per error from
/// `SYNC_INTERVAL`, capped at `SYNC_ERROR_MAX_DELAY`; 0 errors = normal cadence.
fn next_delay(consecutive_errors: u32) -> Duration {
    SYNC_INTERVAL
        .saturating_mul(1u32 << consecutive_errors.min(16))
        .min(SYNC_ERROR_MAX_DELAY)
}

/// The tab that was active when the Space was last shown. A Space is leased to
/// one window at a time, so a file per Space cannot collide between windows:
/// `workspace/active-tab-<space id>` holds the tab id. The pre-keyed single
/// file `workspace/active-tab` (`"<space id> <tab id>"`) is read as fallback.
fn active_tab_file(data_dir: &std::path::Path, space: SpaceId) -> std::path::PathBuf {
    data_dir
        .join("workspace")
        .join(format!("active-tab-{space}"))
}

fn read_active_tab(data_dir: &std::path::Path, space: SpaceId) -> Option<TabId> {
    if let Ok(text) = std::fs::read_to_string(active_tab_file(data_dir, space)) {
        return text.trim().parse().ok();
    }
    let text = std::fs::read_to_string(data_dir.join("workspace").join("active-tab")).ok()?;
    let (saved_space, tab) = text.trim().split_once(' ')?;
    (saved_space.parse::<SpaceId>().ok()? == space)
        .then(|| tab.parse().ok())
        .flatten()
}

fn write_active_tab(data_dir: &std::path::Path, space: SpaceId, tab: TabId) {
    if let Err(error) = labonair_util::fs::atomic_write(
        &active_tab_file(data_dir, space),
        tab.to_string().as_bytes(),
        None,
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

pub(crate) struct BootstrapState {
    pub storage: Arc<WorkspaceStorage>,
    /// Active tab of the claimed Space at the last run, if it is known.
    pub active_tab: Option<TabId>,
    pub lease: WorkspaceLease,
    pub space: StoredSpace,
    pub spaces: Vec<SpaceSummary>,
    pub restore_enabled: bool,
}

pub(crate) struct JoinState {
    pub target_local_id: crate::spaces::SpaceId,
    pub lease: WorkspaceLease,
    pub space: StoredSpace,
    pub summaries: Vec<SpaceSummary>,
    pub conflict: bool,
    /// Set when this transition leaves a Space for good (ADR 0027).
    pub left: Option<LeftSpace>,
}

/// The Space a window left (Close Space) or lost to a deletion.
pub(crate) struct LeftSpace {
    pub local_id: crate::spaces::SpaceId,
    /// `true`: the Space no longer exists, so its tabs close under ADR 0026
    /// (unreferenced sessions end). `false`: it survives for other
    /// participants and its tabs only detach.
    pub deleted: bool,
}

struct SyncPacket {
    storage: Arc<WorkspaceStorage>,
    lease: WorkspaceLease,
    base: StoredSpace,
    local: StoredSpace,
    renew_lease: bool,
    /// Probe of the last full load by the poll loop; `None` forces a full load.
    last_probe: Option<Probe>,
}

struct SyncResult {
    lease: WorkspaceLease,
    space: StoredSpace,
    summaries: Vec<SpaceSummary>,
    conflict: bool,
    resync: bool,
    /// Nothing changed locally or remotely: `space` is the caller's base and
    /// `summaries` is empty. Only the (renewed) lease is meaningful.
    unchanged: bool,
    probe: Probe,
}

pub(crate) fn bootstrap(
    data_dir: std::path::PathBuf,
    instance_id: WorkspaceInstanceId,
    restore_enabled: bool,
) -> Result<BootstrapState, String> {
    let storage = Arc::new(
        WorkspaceStorage::open(data_dir.join("workspace").join("workspace.db"))
            .map_err(|error| error.to_string())?,
    );
    let now = now_seconds();

    if restore_enabled {
        let legacy = crate::session::load_snapshot();
        let mut imported = Vec::new();
        let active_index = legacy.as_ref().map_or(0, |snapshot| {
            snapshot
                .active_space_index
                .min(snapshot.spaces.len().saturating_sub(1))
        });
        if let Some(snapshot) = legacy {
            for entry in snapshot.spaces {
                let tabs = entry
                    .session
                    .tabs
                    .iter()
                    .map(|group| {
                        let payload = SharedTabPayload::from_legacy(group);
                        Ok(StoredTab {
                            id: labonair_workspace_storage::TabId::new(),
                            scrollback_keys: payload.scrollback_keys(),
                            payload: payload.into_value().map_err(|error| error.to_string())?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                imported.push(ImportedSpace {
                    id: labonair_workspace_storage::SpaceId::new(),
                    name: entry.name,
                    identity: serde_json::to_value(entry.session.identity)
                        .map_err(|error| error.to_string())?,
                    tabs,
                });
            }
        }
        storage
            .import_legacy_once(&imported, active_index)
            .map_err(|error| error.to_string())?;
    }

    let (lease, space) = storage
        .claim_startup(instance_id, now, LEASE_TTL, restore_enabled)
        .map_err(|error| error.to_string())?;
    let spaces = storage
        .list_spaces(now)
        .map_err(|error| error.to_string())?;
    let active_tab = read_active_tab(&data_dir, lease.space_id);
    Ok(BootstrapState {
        storage,
        active_tab,
        lease,
        space,
        spaces,
        restore_enabled,
    })
}

pub(crate) fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

impl crate::Workspace {
    pub(crate) fn apply_shared_bootstrap(
        &mut self,
        state: BootstrapState,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let local_active = self.spaces.update(cx, |spaces, cx| {
            spaces.hydrate_shared(&state.spaces, state.lease.space_id, cx)
        });
        let Some(local_active) = local_active else {
            self.pending_shared_error =
                Some("the claimed Space was missing from the catalog".into());
            return;
        };

        self.shared_storage = Some(state.storage);
        self.shared_lease = Some(state.lease.clone());
        self.shared_revision = state.space.revision;
        self.shared_base = Some(state.space.clone());
        self.shared_restore_enabled = state.restore_enabled;
        self.shared_ready = true;
        self.tabs
            .update(cx, |tabs, _| tabs.set_current_space(local_active));

        let restored = self.restore_shared_space_tabs(&state.space, window, cx);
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
        self.cleanup_scrollback(cx);
        self.open_background_sessions(window, cx);
        self.start_shared_sync(cx);
        self.refresh_parked_tabs(cx);
        cx.notify();
    }

    pub(crate) fn notify_shared_startup_error(
        &mut self,
        message: String,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // A failed retry already got its fallback terminal on the first failure.
        let was_ready = self.shared_ready || self.shared_retry_offered.is_some();
        self.shared_ready = false;
        // Only a failed startup (no store yet) can be retried by re-running
        // the bootstrap; join/create failures keep the plain toast.
        let retryable = self.shared_storage.is_none();
        let details = format!(
            "{message}\nData directory: {}",
            labonair_filesystem::paths::data_dir().display()
        );
        let id = labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            let mut note = labonair_notifications::Notification::error(
                "Shared Workspace unavailable",
                "The local Workspace could not connect to its shared state store.",
            )
            .source("workspace")
            .toast_for(Duration::from_secs(8))
            .details(details);
            if retryable {
                note = note.action(RETRY_ACTION, "Retry");
            }
            center.push(note, cx)
        });
        self.shared_retry_offered = if retryable { id } else { None };
        if !was_ready && startup_opens_terminal(cx) {
            self.open_terminal_tab(window, cx);
        }
    }

    /// Reload the saved tabs of all Spaces off the UI thread, so the Spaces
    /// popover and Tabs sidebar can list those of unjoined Spaces.
    // ponytail: another window editing tabs of an unjoined Space without
    // changing its catalog summary shows up on the next popover open.
    pub(crate) fn refresh_parked_tabs(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(storage) = self.shared_storage.clone() else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { storage.load_spaces(now_seconds()) });
        cx.spawn(async move |this, cx| match work.await {
            Ok(stored) => {
                let _ = this.update(cx, |this, cx| {
                    this.spaces
                        .update(cx, |s, cx| s.set_stored_tabs(&stored, cx));
                    cx.notify();
                });
            }
            Err(error) => tracing::warn!(%error, "could not list the tabs of other Spaces"),
        })
        .detach();
    }

    /// Join `space` and activate its saved tab `tab`.
    pub(crate) fn activate_parked_tab(
        &mut self,
        space: crate::spaces::SpaceId,
        tab: TabId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_shared_tab = Some(tab);
        self.switch_space(space, cx);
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
            .shared_unopened_tabs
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
            self.shared_unopened_tabs.remove(&space_id);
        } else {
            self.shared_unopened_tabs.insert(space_id, tabs);
        }
        if !new_ids.is_empty() {
            labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                center.push(
                    labonair_notifications::Notification::warning(
                        "Some shared tabs could not be opened",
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
        let restores = self.pending_shared_bootstrap.is_some()
            || self.pending_shared_space.is_some()
            || self.pending_shared_join.is_some();
        if restores && self.restore_alive.is_none() {
            self.prefetch_restore_sessions(cx);
            return;
        }
        if let Some(state) = self.pending_shared_bootstrap.take() {
            self.apply_shared_bootstrap(state, window, cx);
        }
        if let Some(error) = self.pending_shared_error.take() {
            self.notify_shared_startup_error(error, window, cx);
        }
        if let Some((space, summaries, conflict, resync)) = self.pending_shared_space.take() {
            self.apply_shared_space(space, summaries, conflict, resync, window, cx);
        }
        if let Some(join) = self.pending_shared_join.take() {
            self.apply_shared_join(join, window, cx);
        }
        self.restore_alive = None;
    }

    /// Fetch the background host's sessions for the pending restore (ADR
    /// 0025). An error or timeout counts as "no live sessions": panes replay
    /// their scrollback, as when the host is not running.
    fn prefetch_restore_sessions(&mut self, cx: &mut gpui::Context<Self>) {
        if self.restore_alive_inflight {
            return;
        }
        self.restore_alive_inflight = true;
        let control = crate::host_sessions::host_control(cx);
        cx.spawn(async move |this, cx| {
            let alive = control.list().await.unwrap_or_else(|error| {
                tracing::debug!(%error, "restore without live background sessions");
                Vec::new()
            });
            let _ = this.update(cx, |this, cx| {
                this.restore_alive = Some(alive);
                this.restore_alive_inflight = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn capture_shared_sync_packet(
        &mut self,
        renew_lease: bool,
        cx: &gpui::App,
    ) -> Option<SyncPacket> {
        if self.shared_taken_over {
            // Another window holds this Space: stop writing until the user joins.
            return None;
        }
        if self.shared_transition_pending || self.pending_shared_join.is_some() {
            // The lease is being left or switched: a renew now could re-claim it.
            return None;
        }
        let storage = self.shared_storage.clone()?;
        let lease = self.shared_lease.clone()?;
        let base = self.shared_base.clone()?;
        let active_local_id = self.spaces.read(cx).active_id();
        let active = self.spaces.read(cx).get(active_local_id)?.clone();
        if !active.loaded || active.shared_id != lease.space_id {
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
            if let Some(stored) = self.capture_shared_tab(tab, cx) {
                stored_tabs.push(stored);
            }
        }
        if let Some(unopened) = self.shared_unopened_tabs.get(&active.shared_id) {
            merge_unopened_tabs(&mut stored_tabs, unopened, &base);
        }
        let identity = serde_json::to_value(active.identity).ok()?;
        Some(SyncPacket {
            storage,
            lease,
            base: base.clone(),
            local: StoredSpace {
                id: active.shared_id,
                name: active.name,
                identity,
                revision: base.revision,
                last_used_sequence: base.last_used_sequence,
                tabs: stored_tabs,
                participant_count: base.participant_count,
            },
            renew_lease,
            last_probe: None,
        })
    }

    fn capture_shared_tab(&mut self, tab: &crate::tabs::Tab, cx: &gpui::App) -> Option<StoredTab> {
        let captured = std::cell::RefCell::new(Vec::new());
        let group = self.snapshot_tab(tab, cx, &captured, false)?;
        let payload = SharedTabPayload::capture(&group, |pane| {
            *self.shared_pane_ids.entry(pane).or_default()
        });
        Some(StoredTab {
            id: tab.shared_id,
            scrollback_keys: payload.scrollback_keys(),
            payload: payload.into_value().ok()?,
        })
    }

    /// `(shared Space, shared tab)` of the active tab, when it belongs to the
    /// claimed Space.
    fn active_shared_tab(&self, cx: &gpui::App) -> Option<(SpaceId, TabId)> {
        let lease = self.shared_lease.as_ref()?;
        let tab = self.tabs.read(cx).active()?;
        let space = self.spaces.read(cx).get(tab.space_id)?;
        (space.shared_id == lease.space_id).then_some((lease.space_id, tab.shared_id))
    }

    fn start_shared_sync(&mut self, cx: &mut gpui::Context<Self>) {
        let mut last_lease_renew = Instant::now();
        let mut persisted_active: Option<(SpaceId, TabId)> = None;
        let mut consecutive_errors = 0u32;
        let mut last_error = String::new();
        let mut last_probe: Option<Probe> = None;
        let mut last_capture = Instant::now();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(next_delay(consecutive_errors))
                .await;
            if let Ok(Some(active)) = this.update(cx, |this, cx| this.active_shared_tab(cx)) {
                if persisted_active != Some(active) {
                    persisted_active = Some(active);
                    cx.background_executor()
                        .spawn(async move {
                            write_active_tab(
                                &labonair_filesystem::paths::data_dir(),
                                active.0,
                                active.1,
                            )
                        })
                        .detach();
                }
            }
            let renew_lease = last_lease_renew.elapsed() >= LEASE_RENEW_INTERVAL;
            // Capturing every tab runs on the UI thread, so do it only when
            // local state is dirty, on the fallback cadence, or when a cheap
            // background probe says the store changed.
            let dirty = match this.update(cx, |this, _| this.shared_dirty.take()) {
                Ok(dirty) => dirty,
                Err(_) => break,
            };
            let mut capture = dirty
                || renew_lease
                || last_probe.is_none()
                || last_capture.elapsed() >= CAPTURE_FALLBACK_INTERVAL;
            if !capture {
                let probe_target = this
                    .update(cx, |this, _| {
                        Some((this.shared_storage.clone()?, this.shared_lease.as_ref()?.space_id))
                    })
                    .ok()
                    .flatten();
                if let Some((storage, space_id)) = probe_target {
                    let probed = cx
                        .background_executor()
                        .spawn(async move { storage.probe(space_id, now_seconds()) })
                        .await;
                    capture = match (&probed, &last_probe) {
                        (Ok(probe), last) => needs_full_load(probe, last.as_ref()),
                        (Err(_), _) => true,
                    };
                }
            }
            if !capture {
                continue;
            }
            last_capture = Instant::now();
            let mut packet = match this.update(cx, |this, cx| {
                this.capture_shared_sync_packet(renew_lease, cx)
            }) {
                Ok(Some(packet)) => packet,
                Ok(None) => continue,
                Err(_) => break,
            };
            packet.last_probe = last_probe.clone();
            let renew_requested = packet.renew_lease;
            let request_space = packet.lease.space_id;
            let request_generation = packet.lease.generation;
            let result = cx
                .background_executor()
                .spawn(async move { synchronize(packet, now_seconds()) })
                .await;
            match result {
                Ok(result) => {
                    consecutive_errors = 0;
                    last_error.clear();
                    if renew_requested {
                        last_lease_renew = Instant::now();
                    }
                    let probe = result.probe.clone();
                    let applied = this.update(cx, |this, cx| {
                            if this.shared_lease.as_ref().is_none_or(|lease| {
                                lease.space_id != request_space
                                    || lease.generation != request_generation
                            }) {
                                return false;
                            }
                            this.shared_lease = Some(result.lease.clone());
                            if result.unchanged {
                                return true;
                            }
                            let current_participants =
                                this.shared_base.as_ref().map(|base| base.participant_count);
                            let catalog_changed = this
                                .spaces
                                .read(cx)
                                .shared_catalog_changed(&result.summaries);
                            let changed = result.space.revision != this.shared_revision
                                || current_participants != Some(result.space.participant_count)
                                || catalog_changed;
                            if changed || result.conflict || result.resync {
                                this.pending_shared_space = Some((
                                    result.space,
                                    result.summaries,
                                    result.conflict,
                                    result.resync,
                                ));
                                cx.notify();
                            }
                            true
                        });
                    match applied {
                        // Only remember the probe once the UI took the state;
                        // otherwise the next poll must load again.
                        Ok(true) => last_probe = Some(probe),
                        Ok(false) => last_probe = None,
                        Err(_) => break,
                    }
                }
                Err(labonair_workspace_storage::StoreError::SpaceOccupied(_)) => {
                    if this.update(cx, |this, cx| this.mark_shared_taken_over(cx)).is_err() {
                        break;
                    }
                }
                Err(labonair_workspace_storage::StoreError::SpaceNotFound(_)) => {
                    // The Space was deleted under us (ADR 0027): say so and move on.
                    if this
                        .update(cx, |this, cx| this.recover_from_deleted_space(cx))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(labonair_workspace_storage::StoreError::StaleRevision { .. }) => {
                    // Another writer committed between the read and the CAS.
                    // Keep the local base unchanged and retry next poll.
                }
                Err(error) => {
                    consecutive_errors = consecutive_errors.saturating_add(1);
                    let message = error.to_string();
                    // Log a new message at once, an unchanged one every Nth time.
                    if message != last_error || consecutive_errors.is_multiple_of(SYNC_ERROR_LOG_EVERY) {
                        tracing::warn!(%error, consecutive_errors, "shared Workspace synchronization failed");
                        last_error = message;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn request_shared_space_join(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.pending_shared_join.is_some() || self.shared_transition_pending {
            return;
        }
        let Some(target) = self
            .spaces
            .read(cx)
            .get(target_local_id)
            .map(|space| space.shared_id)
        else {
            return;
        };
        let Some(storage) = self.shared_storage.clone() else {
            return;
        };
        let Some(current_lease) = self.shared_lease.clone() else {
            return;
        };
        let packet = self.capture_shared_sync_packet(true, cx);
        let instance_id = self.shared_instance_id;
        let explicit_rejoin = self.shared_taken_over;
        self.shared_transition_pending = true;
        let work = cx.background_executor().spawn(async move {
            let (mut lease, conflict) = if let Some(packet) = packet {
                let result = synchronize(packet, now_seconds())?;
                (result.lease, result.conflict)
            } else {
                (current_lease, false)
            };
            let now = now_seconds();
            if lease.space_id == target && explicit_rejoin {
                // The user chose to join the Space another window took over.
                lease = storage.join_space(instance_id, target, now, LEASE_TTL)?.0;
            } else if lease.space_id != target {
                lease = match storage.switch_space(&lease, target, now, LEASE_TTL) {
                    Ok((lease, _)) => lease,
                    Err(labonair_workspace_storage::StoreError::LeaseLost) => {
                        storage.join_space(instance_id, target, now, LEASE_TTL)?.0
                    }
                    Err(error) => return Err(error),
                };
            }
            let space = storage.load_space(target, now)?.ok_or(
                labonair_workspace_storage::StoreError::SpaceNotFound(target),
            )?;
            let summaries = storage.list_spaces(now)?;
            Ok(JoinState {
                target_local_id,
                lease,
                space,
                summaries,
                conflict,
                left: None,
            })
        });
        cx.spawn(async move |this, cx| match work.await {
            Ok(join) => {
                let _ = this.update(cx, |this, cx| {
                    this.shared_transition_pending = false;
                    this.pending_shared_join = Some(join);
                    cx.notify();
                });
            }
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.shared_transition_pending = false;
                    this.pending_shared_error = Some(format!(
                        "Could not join the selected Workspace Space: {error}"
                    ));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn request_shared_space_create(
        &mut self,
        target_local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.pending_shared_join.is_some() || self.shared_transition_pending {
            return;
        }
        let Some(target_space) = self.spaces.read(cx).get(target_local_id).cloned() else {
            return;
        };
        let Some(storage) = self.shared_storage.clone() else {
            return;
        };
        let Some(current_lease) = self.shared_lease.clone() else {
            return;
        };
        let packet = self.capture_shared_sync_packet(true, cx);
        let instance_id = self.shared_instance_id;
        let name = target_space.name.clone();
        let identity = serde_json::to_value(target_space.identity).unwrap_or_default();
        let shared_id = target_space.shared_id;
        self.shared_transition_pending = true;
        let work = cx.background_executor().spawn(async move {
            let (mut lease, conflict) = if let Some(packet) = packet {
                let result = synchronize(packet, now_seconds())?;
                (result.lease, result.conflict)
            } else {
                (current_lease, false)
            };
            let now = now_seconds();
            if lease.expires_at <= now {
                lease = storage
                    .join_space(instance_id, lease.space_id, now, LEASE_TTL)?
                    .0;
            }
            storage.create_space(&lease, shared_id, &name, &identity, now)?;
            lease = match storage.switch_space(&lease, shared_id, now, LEASE_TTL) {
                Ok((lease, _)) => lease,
                Err(labonair_workspace_storage::StoreError::LeaseLost) => {
                    storage
                        .join_space(instance_id, shared_id, now, LEASE_TTL)?
                        .0
                }
                Err(error) => return Err(error),
            };
            let space = storage.load_space(shared_id, now)?.ok_or(
                labonair_workspace_storage::StoreError::SpaceNotFound(shared_id),
            )?;
            let summaries = storage.list_spaces(now)?;
            Ok(JoinState {
                target_local_id,
                lease,
                space,
                summaries,
                conflict,
                left: None,
            })
        });
        cx.spawn(async move |this, cx| match work.await {
            Ok(join) => {
                let _ = this.update(cx, |this, cx| {
                    this.shared_transition_pending = false;
                    this.pending_shared_join = Some(join);
                    cx.notify();
                });
            }
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.shared_transition_pending = false;
                    this.pending_shared_error = Some(format!(
                        "Could not create the selected Workspace Space: {error}"
                    ));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Close Space for a Space this window holds (ADR 0027): flush, leave the
    /// lease, delete the Space when nobody else is in it, then claim another
    /// Space (or a fresh one). `lease == None` means the Space is already
    /// gone (deleted elsewhere). Tabs are torn down in `apply_shared_join`.
    fn leave_shared_space(
        &mut self,
        local_id: crate::spaces::SpaceId,
        lease: Option<WorkspaceLease>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(storage) = self.shared_storage.clone() else {
            return;
        };
        let packet = lease
            .as_ref()
            .and_then(|_| self.capture_shared_sync_packet(true, cx));
        let instance_id = self.shared_instance_id;
        self.shared_transition_pending = true;
        let work = cx.background_executor().spawn(async move {
            let mut lease = lease;
            if let Some(packet) = packet {
                // Best effort: publish the last edits before leaving.
                if let Ok(result) = synchronize(packet, now_seconds()) {
                    lease = Some(result.lease);
                }
            }
            let now = now_seconds();
            let deleted = match &lease {
                Some(lease) => {
                    storage.leave_and_delete_if_empty(lease, now)? == LeaveOutcome::Deleted
                }
                // No lease held: nobody else can hold the Space either.
                None => space_close_action(false) == SpaceCloseAction::LeaveAndDelete,
            };
            let (lease, space) = storage.claim_startup(instance_id, now, LEASE_TTL, true)?;
            let summaries = storage.list_spaces(now)?;
            Ok::<_, labonair_workspace_storage::StoreError>((deleted, lease, space, summaries))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.shared_transition_pending = false;
                match result {
                    Ok((deleted, lease, space, summaries)) => {
                        // Only the target is added now; the left Space stays
                        // until its tabs are torn down in `apply_shared_join`.
                        if let Some(summary) = summaries.iter().find(|s| s.id == space.id) {
                            this.spaces
                                .update(cx, |s, cx| s.upsert_shared_summary(summary, cx));
                        }
                        let Some(target_local_id) = this
                            .spaces
                            .read(cx)
                            .find_shared(space.id)
                            .map(|space| space.id)
                        else {
                            return;
                        };
                        this.pending_shared_join = Some(JoinState {
                            target_local_id,
                            lease,
                            space,
                            summaries,
                            conflict: false,
                            left: Some(LeftSpace { local_id, deleted }),
                        });
                    }
                    Err(error) => {
                        labonair_notifications::notify_err::<()>(
                            "Close Space",
                            Err(format!("Could not leave the Space: {error}")),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Space this window holds no longer exists (deleted by another
    /// window while this one was idle). Tell the user and move to another
    /// Space instead of failing the sync loop forever.
    fn recover_from_deleted_space(&mut self, cx: &mut gpui::Context<Self>) {
        if self.shared_transition_pending || self.pending_shared_join.is_some() {
            return;
        }
        let Some(shared) = self.shared_lease.as_ref().map(|lease| lease.space_id) else {
            return;
        };
        let Some(local) = self.spaces.read(cx).find_shared(shared).map(|s| s.id) else {
            return;
        };
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                labonair_notifications::Notification::warning(
                    "Space was deleted",
                    "The Space open in this window was deleted by another window. Its tabs were closed.",
                )
                .source("workspace")
                .dedupe_key("workspace.space-deleted"),
                cx,
            );
        });
        self.leave_shared_space(local, None, cx);
    }

    /// Delete a Space this window has not joined (ADR 0027). Refused while
    /// another window is in it.
    fn delete_unjoined_space(
        &mut self,
        local_id: crate::spaces::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(shared) = self.spaces.read(cx).get(local_id).map(|s| s.shared_id) else {
            return;
        };
        let (Some(storage), Some(lease)) = (self.shared_storage.clone(), self.shared_lease.clone())
        else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            let now = now_seconds();
            storage.delete_space(&lease, shared, now)?;
            storage.list_spaces(now)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ =
                this.update(cx, |this, cx| {
                    match result {
                        Ok(summaries) => {
                            this.spaces
                                .update(cx, |s, cx| s.sync_catalog(&summaries, cx));
                            this.editor_diagnostics.remove(&local_id);
                        }
                        Err(labonair_workspace_storage::StoreError::SpaceOccupied(_)) => {
                            labonair_notifications::notify_err::<()>(
                                "Close Space",
                                Err("The Space is open in another window. Leave it there first."
                                    .into()),
                                cx,
                            );
                        }
                        Err(error) => {
                            labonair_notifications::notify_err::<()>(
                                "Close Space",
                                Err(format!("Could not delete the Space: {error}")),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
        })
        .detach();
    }

    /// Last step of Close Space, after the dirty confirmation (ADR 0027):
    /// leave the Space (and delete it when nobody else is in it).
    pub(crate) fn finish_close_space(
        &mut self,
        id: crate::spaces::SpaceId,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(space) = self.spaces.read(cx).get(id).cloned() else {
            return;
        };
        let lease = self.shared_lease.clone().filter(|_| self.shared_ready);
        let Some(lease) = lease else {
            // No shared store: the Space only exists locally.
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
        if self.pending_shared_join.is_some() || self.shared_transition_pending {
            labonair_notifications::notify_err::<()>(
                "Close Space",
                Err("Another Space change is in progress. Try again in a moment.".into()),
                cx,
            );
            return;
        }
        if space.loaded && space.shared_id == lease.space_id {
            self.leave_shared_space(id, Some(lease), cx);
        } else {
            self.delete_unjoined_space(id, cx);
        }
    }

    /// Final sync + lease release for window close and quit. Blocks the
    /// caller for at most `QUIT_SYNC_TIMEOUT` so the last layout edits are
    /// committed and the lease is gone before the process exits; on timeout it
    /// logs and continues (quit never hangs).
    pub fn release_shared_lease(&mut self, cx: &mut gpui::Context<Self>) {
        if self.shared_release_started {
            return;
        }
        self.shared_release_started = true;
        let (Some(storage), Some(lease)) = (self.shared_storage.clone(), self.shared_lease.clone())
        else {
            return;
        };
        let restore_enabled = self.shared_restore_enabled;
        let packet = self.capture_shared_sync_packet(true, cx);
        let done = run_bounded(QUIT_SYNC_TIMEOUT, move || {
            final_sync_and_release(packet, &storage, lease, restore_enabled, now_seconds())
        });
        if done.is_none() {
            tracing::warn!(
                timeout_ms = QUIT_SYNC_TIMEOUT.as_millis() as u64,
                "final shared Workspace sync/release timed out; the lease expires on its own"
            );
        }
    }

    /// Another window now holds the Space this window lost its lease on: stop
    /// writing and warn once, with an explicit Join action.
    fn mark_shared_taken_over(&mut self, cx: &mut gpui::Context<Self>) {
        if self.shared_taken_over {
            return;
        }
        self.shared_taken_over = true;
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                labonair_notifications::Notification::warning(
                    "Space was taken over by another window",
                    "Changes in this window are no longer saved. Join the Space to continue; local unsaved changes are replaced by its shared state.",
                )
                .source("workspace")
                .dedupe_key("workspace.space-taken-over")
                .action(REJOIN_ACTION, "Join"),
                cx,
            );
        });
        cx.notify();
    }

    /// Explicit join of the taken-over Space (notification action).
    /// `Session: Save Now`: capture the open tabs at the next sync tick instead
    /// of waiting for a change or the fallback cadence.
    pub(crate) fn save_session_now(&mut self, cx: &mut gpui::Context<Self>) {
        let note = if self.shared_ready {
            self.save_session_soon(cx);
            labonair_notifications::Notification::info("Session", "Saving the open tabs\u{2026}")
        } else {
            labonair_notifications::Notification::warning(
                "Session not saved",
                "Workspace storage is not ready yet.",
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

    pub(crate) fn rejoin_taken_over_space(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(shared_id) = self.shared_lease.as_ref().map(|lease| lease.space_id) else {
            return;
        };
        let local = self
            .spaces
            .read(cx)
            .find_shared(shared_id)
            .map(|space| space.id);
        if let Some(local) = local {
            self.request_shared_space_join(local, cx);
        }
    }

    fn apply_shared_space(
        &mut self,
        space: StoredSpace,
        summaries: Vec<SpaceSummary>,
        conflict: bool,
        resync: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let revision_changed = space.revision != self.shared_revision;
        // Spaces deleted elsewhere vanish; none of them is the loaded one (its
        // deletion surfaces as `SpaceNotFound`), so no tabs are involved.
        self.spaces
            .update(cx, |spaces, cx| spaces.sync_catalog(&summaries, cx));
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
        let remote_by_id: std::collections::HashMap<_, _> =
            space.tabs.iter().map(|tab| (tab.id, tab)).collect();
        let removed_local = self
            .tabs
            .read(cx)
            .tabs_in_space(local_space_id)
            .into_iter()
            .filter(|tab| !remote_by_id.contains_key(&tab.shared_id))
            .map(|tab| tab.id)
            .collect::<Vec<_>>();
        for tab_id in removed_local {
            if let Some(tab) = self.tabs.update(cx, |tabs, cx| tabs.close(tab_id, cx)) {
                self.retire_closed_tab(&tab, cx);
            }
        }

        let mut resume_gate = AutoRunGate::default();
        let mut unopened = Vec::new();
        for stored in &space.tabs {
            let local = self
                .tabs
                .read(cx)
                .tabs_in_space(local_space_id)
                .into_iter()
                .find(|tab| tab.shared_id == stored.id)
                .cloned();
            if local
                .as_ref()
                .and_then(|tab| self.capture_shared_tab(tab, cx))
                .is_some_and(|current| current == *stored)
            {
                continue;
            }
            if let Some(local_id) = local.map(|tab| tab.id) {
                if let Some(tab) = self.tabs.update(cx, |tabs, cx| tabs.close(local_id, cx)) {
                    self.retire_tab(&tab, cx);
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
        self.tabs.update(cx, |tabs, cx| {
            tabs.reorder_shared_space(
                local_space_id,
                &space.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
                cx,
            )
        });

        self.spaces.update(cx, |spaces, cx| {
            spaces.set_shared_loaded(space.id, true, space.participant_count, cx);
            spaces.update_shared_summary(
                &SpaceSummary {
                    id: space.id,
                    name: space.name.clone(),
                    identity: space.identity.clone(),
                    last_used_sequence: space.last_used_sequence,
                    participant_count: space.participant_count,
                    tab_count: space.tabs.len() as u32,
                },
                cx,
            );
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
        if self.spaces.read(cx).active_id() == local_space_id {
            self.apply_space_switch(local_space_id, cx);
        }

        self.shared_revision = space.revision;
        self.shared_base = Some(space.clone());
        if conflict {
            labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                center.push(
                    labonair_notifications::Notification::warning(
                        "Workspace changed elsewhere",
                        "A concurrent edit touched the same tab or ordering. The latest shared state was loaded; repeat the local change if needed.",
                    )
                    .source("workspace")
                    .toast_for(Duration::from_secs(8)),
                    cx,
                );
            });
        } else if resync {
            tracing::info!(space_id = %space.id, "reloaded shared Workspace after change-log gap");
        }
        if revision_changed {
            self.cleanup_scrollback(cx);
        }
        self.refresh_parked_tabs(cx);
        cx.notify();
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
        let deleted =
            SpaceCloseAction::from_deleted(join.left.as_ref().is_some_and(|left| left.deleted));
        let old_shared = self.spaces.read(cx).get(old_local_id).map(|s| s.shared_id);
        for tab in self
            .tabs
            .update(cx, |tabs, cx| tabs.close_by_space(old_local_id, cx))
        {
            if deleted == SpaceCloseAction::LeaveAndDelete {
                self.retire_closed_tab(&tab, cx);
            } else {
                self.retire_tab(&tab, cx);
            }
        }
        if join.left.is_some() {
            self.editor_diagnostics.remove(&old_local_id);
            if let Some(shared) = old_shared {
                self.shared_unopened_tabs.remove(&shared);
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

        self.spaces
            .update(cx, |spaces, cx| spaces.sync_catalog(&join.summaries, cx));
        self.shared_lease = Some(join.lease);
        self.shared_taken_over = false;
        self.shared_revision = join.space.revision;
        self.shared_base = Some(join.space.clone());
        self.tabs
            .update(cx, |tabs, _| tabs.set_current_space(join.target_local_id));
        self.spaces.update(cx, |spaces, cx| {
            spaces.set_shared_loaded(join.space.id, true, join.space.participant_count, cx);
            spaces.update_shared_summary(
                &SpaceSummary {
                    id: join.space.id,
                    name: join.space.name.clone(),
                    identity: join.space.identity.clone(),
                    last_used_sequence: join.space.last_used_sequence,
                    participant_count: join.space.participant_count,
                    tab_count: join.space.tabs.len() as u32,
                },
                cx,
            );
        });
        let restored = self.restore_shared_space_tabs(&join.space, window, cx);
        if let Some(id) = restored.first().copied() {
            self.select_tab(id, window, cx);
        }
        self.apply_space_switch(join.target_local_id, cx);
        if let Some(wanted) = self.pending_shared_tab.take() {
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
        self.open_background_sessions(window, cx);
        self.refresh_parked_tabs(cx);
        if join.conflict {
            labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                center.push(
                    labonair_notifications::Notification::warning(
                        "Workspace changed elsewhere",
                        "A concurrent edit touched the same tab or ordering. The latest shared state was loaded; repeat the local change if needed.",
                    )
                    .source("workspace")
                    .toast_for(Duration::from_secs(8)),
                    cx,
                );
            });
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

/// Final save + release for quit/close (runs on a bounded helper thread). A
/// failed save is logged and the lease is released regardless.
fn final_sync_and_release(
    packet: Option<SyncPacket>,
    storage: &WorkspaceStorage,
    lease: WorkspaceLease,
    restore_enabled: bool,
    now: i64,
) {
    let lease = match packet.map(|packet| synchronize(packet, now)) {
        Some(Ok(result)) => result.lease,
        Some(Err(error)) => {
            tracing::warn!(%error, "final shared Workspace save failed before release");
            lease
        }
        None => lease,
    };
    if let Err(error) = storage.release(&lease, now, restore_enabled) {
        tracing::warn!(%error, "failed to release shared Workspace lease");
    }
}

fn synchronize(
    packet: SyncPacket,
    now: i64,
) -> Result<SyncResult, labonair_workspace_storage::StoreError> {
    let lease = if packet.renew_lease {
        match packet.storage.renew(&packet.lease, now, LEASE_TTL) {
            Ok(lease) => lease,
            // Silent rejoin only if the Space was merely idle; an occupied
            // Space fails with `SpaceOccupied` (joining must be explicit).
            Err(labonair_workspace_storage::StoreError::LeaseLost) => {
                packet
                    .storage
                    .rejoin_if_idle(
                        packet.lease.instance_id,
                        packet.lease.space_id,
                        now,
                        LEASE_TTL,
                    )?
                    .0
            }
            Err(error) => return Err(error),
        }
    } else {
        packet.lease
    };
    let probe = packet.storage.probe(lease.space_id, now)?;
    let local_edited = packet.local.name != packet.base.name
        || packet.local.identity != packet.base.identity
        || packet.local.tabs != packet.base.tabs;
    if !local_edited && !needs_full_load(&probe, packet.last_probe.as_ref()) {
        return Ok(SyncResult {
            lease,
            space: packet.base,
            summaries: Vec::new(),
            conflict: false,
            resync: false,
            unchanged: true,
            probe,
        });
    }
    let remote = packet.storage.load_space(lease.space_id, now)?.ok_or(
        labonair_workspace_storage::StoreError::SpaceNotFound(lease.space_id),
    )?;
    let changes = packet
        .storage
        .changes_since(lease.space_id, packet.base.revision)?;
    let resync = changes.requires_snapshot;
    let conflict = has_conflict(&packet.base, &packet.local, &remote);
    let final_space = if conflict {
        remote
    } else {
        let desired = merge_local_changes(&packet.base, &packet.local, &remote);
        let mut revision = remote.revision;
        revision = persist_desired(&packet.storage, &lease, &remote, &desired, revision, now)?;
        let _ = revision;
        packet.storage.load_space(lease.space_id, now)?.ok_or(
            labonair_workspace_storage::StoreError::SpaceNotFound(lease.space_id),
        )?
    };
    let summaries = packet.storage.list_spaces(now)?;
    Ok(SyncResult {
        lease,
        space: final_space,
        summaries,
        conflict,
        resync,
        unchanged: false,
        probe,
    })
}

struct DesiredSpace {
    name: String,
    identity: serde_json::Value,
    tabs: Vec<StoredTab>,
}

fn has_conflict(base: &StoredSpace, local: &StoredSpace, remote: &StoredSpace) -> bool {
    if local.name != base.name && remote.name != base.name && local.name != remote.name {
        return true;
    }
    if local.identity != base.identity
        && remote.identity != base.identity
        && local.identity != remote.identity
    {
        return true;
    }

    let base_tabs = base
        .tabs
        .iter()
        .map(|tab| (tab.id, tab))
        .collect::<std::collections::HashMap<_, _>>();
    let local_tabs = local
        .tabs
        .iter()
        .map(|tab| (tab.id, tab))
        .collect::<std::collections::HashMap<_, _>>();
    let remote_tabs = remote
        .tabs
        .iter()
        .map(|tab| (tab.id, tab))
        .collect::<std::collections::HashMap<_, _>>();
    for id in base_tabs
        .keys()
        .chain(local_tabs.keys())
        .chain(remote_tabs.keys())
        .copied()
        .collect::<std::collections::HashSet<_>>()
    {
        let before = base_tabs.get(&id).copied();
        let ours = local_tabs.get(&id).copied();
        let theirs = remote_tabs.get(&id).copied();
        if ours != before && theirs != before && ours != theirs {
            return true;
        }
    }

    let base_order = base.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let local_order = local.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let remote_order = remote.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let base_ids = base_order
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let local_ids = local_order
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let remote_ids = remote_order
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let common = base_ids
        .intersection(&local_ids)
        .filter(|id| remote_ids.contains(id))
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let filter_common = |order: &[labonair_workspace_storage::TabId]| {
        order
            .iter()
            .copied()
            .filter(|id| common.contains(id))
            .collect::<Vec<_>>()
    };
    let base_common = filter_common(&base_order);
    let local_common = filter_common(&local_order);
    let remote_common = filter_common(&remote_order);
    let local_reordered = local_common != base_common;
    let remote_reordered = remote_common != base_common;
    local_reordered && remote_reordered && local_common != remote_common
}

fn merge_local_changes(
    base: &StoredSpace,
    local: &StoredSpace,
    remote: &StoredSpace,
) -> DesiredSpace {
    let base_tabs = base
        .tabs
        .iter()
        .map(|tab| (tab.id, tab.clone()))
        .collect::<std::collections::HashMap<_, _>>();
    let local_tabs = local
        .tabs
        .iter()
        .map(|tab| (tab.id, tab.clone()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut merged = remote
        .tabs
        .iter()
        .map(|tab| (tab.id, tab.clone()))
        .collect::<std::collections::HashMap<_, _>>();

    for id in base_tabs
        .keys()
        .chain(local_tabs.keys())
        .copied()
        .collect::<std::collections::HashSet<_>>()
    {
        let before = base_tabs.get(&id);
        let ours = local_tabs.get(&id);
        let theirs = merged.get(&id);
        if ours != before && theirs == before {
            if let Some(tab) = ours {
                merged.insert(id, tab.clone());
            } else {
                merged.remove(&id);
            }
        }
    }

    let base_order = base.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let local_order = local.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let remote_order = remote.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
    let base_ids = base_order
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let common = base_ids
        .intersection(&local_order.iter().copied().collect())
        .filter(|id| remote_order.contains(id))
        .copied()
        .collect::<std::collections::HashSet<_>>();
    let common_order = |order: &[labonair_workspace_storage::TabId]| {
        order
            .iter()
            .copied()
            .filter(|id| common.contains(id))
            .collect::<Vec<_>>()
    };
    let local_reordered = common_order(&local_order) != common_order(&base_order);
    let remote_reordered = common_order(&remote_order) != common_order(&base_order);
    let mut order = if local_reordered && !remote_reordered {
        local_order.clone()
    } else {
        remote_order.clone()
    };
    for id in local_order.iter().chain(remote_order.iter()).copied() {
        if merged.contains_key(&id) && !order.contains(&id) {
            order.push(id);
        }
    }
    order.retain(|id| merged.contains_key(id));
    let tabs = order
        .into_iter()
        .filter_map(|id| merged.remove(&id))
        .collect();
    DesiredSpace {
        name: if local.name != base.name {
            local.name.clone()
        } else {
            remote.name.clone()
        },
        identity: if local.identity != base.identity {
            local.identity.clone()
        } else {
            remote.identity.clone()
        },
        tabs,
    }
}

fn persist_desired(
    storage: &WorkspaceStorage,
    lease: &WorkspaceLease,
    remote: &StoredSpace,
    desired: &DesiredSpace,
    mut revision: u64,
    now: i64,
) -> Result<u64, labonair_workspace_storage::StoreError> {
    let desired_tabs = desired
        .tabs
        .iter()
        .map(|tab| (tab.id, tab))
        .collect::<std::collections::HashMap<_, _>>();
    let mut current_ids = remote.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();

    for current in &remote.tabs {
        if !desired_tabs.contains_key(&current.id) {
            revision = storage.apply_change(
                lease,
                revision,
                WorkspaceChange::RemoveTab { tab_id: current.id },
                now,
            )?;
            current_ids.retain(|id| *id != current.id);
        }
    }

    for wanted in &desired.tabs {
        if let Some(current) = remote.tabs.iter().find(|tab| tab.id == wanted.id) {
            if current != wanted {
                revision = storage.apply_change(
                    lease,
                    revision,
                    WorkspaceChange::UpdateTab {
                        tab: (*wanted).clone(),
                    },
                    now,
                )?;
            }
        }
    }

    for (position, wanted) in desired.tabs.iter().enumerate() {
        if !current_ids.contains(&wanted.id) {
            let position = position.min(current_ids.len());
            revision = storage.apply_change(
                lease,
                revision,
                WorkspaceChange::AddTab {
                    tab: (*wanted).clone(),
                    position: position as u32,
                },
                now,
            )?;
            current_ids.insert(position, wanted.id);
        }
    }

    for (position, wanted) in desired.tabs.iter().enumerate() {
        if current_ids.get(position) != Some(&wanted.id) {
            revision = storage.apply_change(
                lease,
                revision,
                WorkspaceChange::MoveTab {
                    tab_id: wanted.id,
                    position: position as u32,
                },
                now,
            )?;
            if let Some(old) = current_ids.iter().position(|id| *id == wanted.id) {
                current_ids.remove(old);
            }
            current_ids.insert(position, wanted.id);
        }
    }

    if desired.name != remote.name {
        revision = storage.apply_change(
            lease,
            revision,
            WorkspaceChange::RenameSpace {
                name: desired.name.clone(),
            },
            now,
        )?;
    }
    if desired.identity != remote.identity {
        revision = storage.apply_change(
            lease,
            revision,
            WorkspaceChange::SetIdentity {
                identity: desired.identity.clone(),
            },
            now,
        )?;
    }
    Ok(revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(payload: &str) -> StoredTab {
        StoredTab {
            id: labonair_workspace_storage::TabId::new(),
            payload: serde_json::json!({"payload": payload}),
            scrollback_keys: Vec::new(),
        }
    }

    fn space(tabs: Vec<StoredTab>) -> StoredSpace {
        StoredSpace {
            id: labonair_workspace_storage::SpaceId::new(),
            name: "Default".into(),
            identity: serde_json::json!({"kind":"standalone"}),
            revision: 1,
            last_used_sequence: 1,
            tabs,
            participant_count: 1,
        }
    }

    #[test]
    fn independent_tab_additions_merge_without_losing_either_writer() {
        let base = space(Vec::new());
        let local_tab = tab("local");
        let remote_tab = tab("remote");
        let local = space(vec![local_tab.clone()]);
        let remote = space(vec![remote_tab.clone()]);

        assert!(!has_conflict(&base, &local, &remote));
        let merged = merge_local_changes(&base, &local, &remote);
        assert_eq!(
            merged
                .tabs
                .iter()
                .map(|tab| tab.id)
                .collect::<std::collections::HashSet<_>>(),
            [local_tab.id, remote_tab.id].into_iter().collect()
        );
    }

    #[test]
    fn concurrent_edits_to_the_same_tab_are_a_visible_conflict() {
        let original = tab("base");
        let base = space(vec![original.clone()]);
        let mut local_tab = original.clone();
        local_tab.payload = serde_json::json!({"payload":"local edit"});
        let mut remote_tab = original.clone();
        remote_tab.payload = serde_json::json!({"payload":"remote edit"});
        let local = space(vec![local_tab]);
        let remote = space(vec![remote_tab.clone()]);

        assert!(has_conflict(&base, &local, &remote));
        assert_eq!(remote.tabs[0], remote_tab);
    }

    #[test]
    fn independent_tab_update_and_remote_addition_both_survive() {
        let original = tab("base");
        let base = space(vec![original.clone()]);
        let mut local_edit = original.clone();
        local_edit.payload = serde_json::json!({"payload":"local edit"});
        let local = space(vec![local_edit.clone()]);
        let remote_add = tab("remote add");
        let remote = space(vec![original, remote_add.clone()]);

        assert!(!has_conflict(&base, &local, &remote));
        let merged = merge_local_changes(&base, &local, &remote);
        assert_eq!(merged.tabs, vec![local_edit, remote_add]);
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
    fn active_tab_of_two_spaces_does_not_collide_and_legacy_file_is_read() {
        let dir = std::env::temp_dir().join(format!("labonair-active-tab-{}", TabId::new()));
        std::fs::create_dir_all(dir.join("workspace")).unwrap();
        let (a, b, tab_a, tab_b) = (SpaceId::new(), SpaceId::new(), TabId::new(), TabId::new());
        write_active_tab(&dir, a, tab_a);
        write_active_tab(&dir, b, tab_b);
        assert_eq!(read_active_tab(&dir, a), Some(tab_a));
        assert_eq!(read_active_tab(&dir, b), Some(tab_b));

        let legacy = SpaceId::new();
        std::fs::write(
            dir.join("workspace/active-tab"),
            format!("{legacy} {tab_a}"),
        )
        .unwrap();
        assert_eq!(read_active_tab(&dir, legacy), Some(tab_a));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn next_delay_backs_off_and_is_capped() {
        assert_eq!(next_delay(0), SYNC_INTERVAL);
        assert_eq!(next_delay(1), SYNC_INTERVAL * 2);
        assert_eq!(next_delay(2), SYNC_INTERVAL * 4);
        assert_eq!(next_delay(10), SYNC_ERROR_MAX_DELAY);
        assert_eq!(next_delay(u32::MAX), SYNC_ERROR_MAX_DELAY);
    }

    const T0: i64 = 1_800_000_000;

    /// A claimed Space plus a packet whose local state adds one tab.
    fn claimed(
        storage: &Arc<WorkspaceStorage>,
        instance: WorkspaceInstanceId,
        now: i64,
        add_tab: bool,
    ) -> SyncPacket {
        let (lease, base) = storage
            .claim_startup(instance, now, LEASE_TTL, true)
            .unwrap();
        let mut local = base.clone();
        if add_tab {
            local.tabs.push(tab("local"));
        }
        SyncPacket {
            storage: storage.clone(),
            lease,
            base,
            local,
            renew_lease: true,
            last_probe: None,
        }
    }

    #[test]
    fn final_sync_commits_last_edit_and_releases_before_returning() {
        let storage = Arc::new(WorkspaceStorage::in_memory().unwrap());
        let packet = claimed(&storage, WorkspaceInstanceId::new(), T0, true);
        let (lease, space_id) = (packet.lease.clone(), packet.lease.space_id);
        final_sync_and_release(Some(packet), &storage, lease.clone(), true, T0 + 1);
        // Committed, and no participant remains, so a restart reclaims it.
        let stored = storage.load_space(space_id, T0 + 1).unwrap().unwrap();
        assert_eq!(stored.tabs.len(), 1);
        assert_eq!(stored.participant_count, 0);
        assert!(matches!(
            storage.renew(&lease, T0 + 1, LEASE_TTL),
            Err(labonair_workspace_storage::StoreError::LeaseLost)
        ));
        let (_, reclaimed) = storage
            .claim_startup(WorkspaceInstanceId::new(), T0 + 2, LEASE_TTL, true)
            .unwrap();
        assert_eq!(reclaimed.id, space_id);
    }

    #[test]
    fn run_bounded_returns_in_time_and_never_hangs() {
        assert_eq!(run_bounded(Duration::from_secs(5), || 7), Some(7));
        let started = Instant::now();
        let slow = run_bounded(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_secs(3))
        });
        assert!(slow.is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn lost_lease_rejoins_silently_only_when_the_space_is_idle() {
        use labonair_workspace_storage::StoreError;
        let storage = Arc::new(WorkspaceStorage::in_memory().unwrap());
        let a = WorkspaceInstanceId::new();
        let packet = claimed(&storage, a, T0, false);
        let space_id = packet.lease.space_id;
        let spare = SyncPacket {
            storage: storage.clone(),
            lease: packet.lease.clone(),
            base: packet.base.clone(),
            local: packet.local.clone(),
            renew_lease: true,
            last_probe: None,
        };

        // Idle: lease lapsed (sleep), nobody else came -> silent rejoin.
        let result = synchronize(packet, T0 + 100).unwrap();
        assert_eq!(result.lease.space_id, space_id);
        assert_ne!(result.lease.generation, spare.lease.generation);

        // Taken over: B joins explicitly after A's lease lapsed again.
        let later = T0 + 1000;
        storage
            .join_space(WorkspaceInstanceId::new(), space_id, later, LEASE_TTL)
            .unwrap();
        let mut stale = spare;
        stale.lease = result.lease;
        stale.local.tabs.push(tab("unsaved"));
        assert!(matches!(
            synchronize(stale, later),
            Err(StoreError::SpaceOccupied(id)) if id == space_id
        ));
        // Nothing of A's edit was written.
        let stored = storage.load_space(space_id, later).unwrap().unwrap();
        assert!(stored.tabs.is_empty());
        assert_eq!(stored.participant_count, 1);
    }

    #[test]
    fn a_space_deleted_while_this_window_was_idle_surfaces_as_space_not_found() {
        use labonair_workspace_storage::StoreError;
        let storage = Arc::new(WorkspaceStorage::in_memory().unwrap());
        let packet = claimed(&storage, WorkspaceInstanceId::new(), T0, false);
        let space_id = packet.lease.space_id;
        // A idles past its lease; B joins the Space and, as the last
        // participant, closes it (ADR 0027).
        let later = T0 + 1000;
        let (lease_b, _) = storage
            .join_space(WorkspaceInstanceId::new(), space_id, later, LEASE_TTL)
            .unwrap();
        storage.leave_and_delete_if_empty(&lease_b, later).unwrap();
        let mut idle = packet;
        idle.renew_lease = true;
        assert!(matches!(
            synchronize(idle, later),
            Err(StoreError::SpaceNotFound(id)) if id == space_id
        ));
        // Nothing was silently recreated.
        assert!(storage.list_spaces(later).unwrap().is_empty());
    }

    #[test]
    fn unchanged_probe_skips_the_full_load_and_a_change_triggers_it() {
        let storage = Arc::new(WorkspaceStorage::in_memory().unwrap());
        let mut packet = claimed(&storage, WorkspaceInstanceId::new(), T0, false);
        let probe = storage.probe(packet.lease.space_id, T0).unwrap();
        assert!(!needs_full_load(&probe, Some(&probe)));
        assert!(needs_full_load(&probe, None));

        packet.last_probe = Some(probe);
        let lease = packet.lease.clone();
        let base = packet.base.clone();
        let again = SyncPacket {
            storage: storage.clone(),
            lease: lease.clone(),
            base: base.clone(),
            local: base.clone(),
            renew_lease: false,
            last_probe: packet.last_probe.clone(),
        };
        let quiet = synchronize(packet, T0).unwrap();
        assert!(quiet.unchanged && quiet.summaries.is_empty());

        // A remote commit changes the probe: the full path runs.
        storage
            .apply_change(
                &lease,
                base.revision,
                WorkspaceChange::AddTab {
                    tab: tab("remote"),
                    position: 0,
                },
                T0,
            )
            .unwrap();
        let loaded = synchronize(again, T0).unwrap();
        assert!(!loaded.unchanged);
        assert_eq!(loaded.space.tabs.len(), 1);
    }

    #[gpui::test]
    fn missing_settings_do_not_open_a_startup_terminal(cx: &mut gpui::TestAppContext) {
        assert!(!cx.update(|cx| startup_opens_terminal(cx)));
    }
}
