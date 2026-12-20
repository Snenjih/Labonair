// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! GPUI client of the host's Workspace API (ADR 0007, protocol v7).
//!
//! The host is the only writer: every method here sends a request on the
//! background executor and never touches the local snapshot. The snapshot
//! changes only when the host answers a claim/join/create or pushes a
//! `WorkspaceChanged` batch. `Workspace` reconciles its tabs against that
//! snapshot (`shared_workspace.rs`).

use gpui::{Context, EventEmitter, Task};
use labonair_layout::tree_intent::TreeIntent;
use labonair_settings::Settings as _;
use labonair_terminal_host::client::{ClientError, HostClient};
use labonair_terminal_host::link::Link;
use labonair_terminal_host::spawn::shared_client;
use labonair_workspace_storage::{
    ChangeBatch, LeaveOutcome, SpaceId, SpaceSummary, StoredSpace, TabId, WorkspaceChange,
    WorkspaceInstanceId,
};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Stopped,
    Starting,
    Connected,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerWorkspaceEvent {
    ConnectionChanged,
    SpaceChanged { revision: u64 },
    SpacesChanged,
}

impl ConnectionState {
    /// The server is not running and nothing is starting it (stopped, crashed
    /// or failed to start).
    pub fn is_down(&self) -> bool {
        matches!(self, Self::Stopped | Self::Failed(_))
    }
}

/// The Workspace shows the "Labonair Server Is Stopped" empty state instead
/// of its tabs (ADR 0007 decision 6): the server is down and no tab is open.
pub fn shows_stopped_screen(state: &ConnectionState, has_tabs: bool) -> bool {
    state.is_down() && !has_tabs
}

/// What the host pushes to this connection.
enum Push {
    Changed(SpaceId, ChangeBatch),
    Spaces(Vec<SpaceSummary>),
    /// The link owner's state changed (ADR 0006).
    Link(Link),
}

/// A claimed startup Space with the connection it was claimed on.
struct Claimed {
    client: HostClient,
    connection: u64,
    space: StoredSpace,
    generation: u64,
    spaces: Vec<SpaceSummary>,
}

fn claim(
    client: &HostClient,
    instance_id: WorkspaceInstanceId,
    restore: bool,
) -> Result<Claimed, String> {
    let connection = match client.current_link() {
        Link::Connected { generation, .. } => generation,
        other => return Err(other.describe()),
    };
    let (space, generation) = client
        .workspace_claim(instance_id, restore)
        .map_err(|e| e.to_string())?;
    let spaces = client.workspace_list_spaces().map_err(|e| e.to_string())?;
    Ok(Claimed {
        client: client.clone(),
        connection,
        space,
        generation,
        spaces,
    })
}

/// Commit `changes` one after another, each at the revision the previous one
/// produced. Blocking; run it off the UI thread.
fn apply_chain(
    client: &HostClient,
    space_id: SpaceId,
    mut revision: u64,
    changes: Vec<WorkspaceChange>,
) -> Result<u64, ClientError> {
    for change in changes {
        revision = client.workspace_apply(space_id, revision, change)?.revision;
    }
    Ok(revision)
}

/// See [`ServerWorkspace::quit_handle`].
pub(crate) struct QuitHandle {
    client: HostClient,
    space_id: SpaceId,
    revision: u64,
}

impl QuitHandle {
    /// Commit on top of `revision` when the snapshot has not caught up with
    /// this window's own last commit yet.
    pub(crate) fn at_least(mut self, revision: u64) -> Self {
        self.revision = self.revision.max(revision);
        self
    }

    /// Blocking: commit `changes`, then close the connection so the host
    /// releases the lease (keeping the Space when restore is on). A failed
    /// commit is logged and the connection still closes.
    pub(crate) fn finish(self, changes: Vec<WorkspaceChange>) {
        if let Err(error) = apply_chain(&self.client, self.space_id, self.revision, changes) {
            tracing::warn!(%error, "final workspace commit failed before closing the connection");
        }
        self.client.disconnect();
    }
}

pub struct ServerWorkspace {
    data_dir: PathBuf,
    instance_id: WorkspaceInstanceId,
    /// Whether the held Space is kept when the connection closes (the
    /// `session_restore` setting).
    restore: bool,
    state: ConnectionState,
    client: Option<HostClient>,
    generation: Option<u64>,
    /// The connection generation the held lease belongs to.
    connection: Option<u64>,
    /// The connection generation a claim is in flight for.
    claiming: Option<u64>,
    space: Option<StoredSpace>,
    spaces: Vec<SpaceSummary>,
}

impl EventEmitter<ServerWorkspaceEvent> for ServerWorkspace {}

/// Result of applying a pushed batch to a local snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchOutcome {
    /// The snapshot now matches the batch (stale changes were skipped).
    Applied,
    /// The batch cannot be applied contiguously; reload the whole Space.
    NeedsSnapshot,
}

/// Apply one change to the tabs, name and identity of `space`.
pub(crate) fn apply_change_in_place(space: &mut StoredSpace, change: &WorkspaceChange) {
    match change {
        WorkspaceChange::AddTab { tab, position } => {
            let at = (*position as usize).min(space.tabs.len());
            space.tabs.insert(at, tab.clone());
        }
        WorkspaceChange::RemoveTab { tab_id } => space.tabs.retain(|t| t.id != *tab_id),
        WorkspaceChange::MoveTab { tab_id, position } => {
            if let Some(from) = space.tabs.iter().position(|t| t.id == *tab_id) {
                let tab = space.tabs.remove(from);
                let at = (*position as usize).min(space.tabs.len());
                space.tabs.insert(at, tab);
            }
        }
        WorkspaceChange::UpdateTab { tab } => {
            if let Some(slot) = space.tabs.iter_mut().find(|t| t.id == tab.id) {
                *slot = tab.clone();
            }
        }
        WorkspaceChange::RenameSpace { name } => space.name = name.clone(),
        WorkspaceChange::SetIdentity { identity } => space.identity = identity.clone(),
    }
}

/// Apply `batch` to `space`. Changes at or below the snapshot revision are
/// already included and skipped; a gap in revisions requires a reload.
pub(crate) fn apply_batch(space: &mut StoredSpace, batch: &ChangeBatch) -> BatchOutcome {
    if batch.requires_snapshot {
        return BatchOutcome::NeedsSnapshot;
    }
    for committed in &batch.changes {
        if committed.revision <= space.revision {
            continue;
        }
        if committed.revision != space.revision + 1 {
            return BatchOutcome::NeedsSnapshot;
        }
        apply_change_in_place(space, &committed.change);
        space.revision = committed.revision;
    }
    BatchOutcome::Applied
}

impl ServerWorkspace {
    /// Does not connect; call [`Self::connect`].
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            instance_id: WorkspaceInstanceId::new(),
            restore: true,
            state: ConnectionState::Stopped,
            connection: None,
            claiming: None,
            client: None,
            generation: None,
            space: None,
            spaces: Vec::new(),
        }
    }

    pub fn state(&self) -> &ConnectionState {
        &self.state
    }

    /// The lease generation of the held Space, if any.
    pub fn generation(&self) -> Option<u64> {
        self.generation
    }

    pub fn space(&self) -> Option<&StoredSpace> {
        self.space.as_ref()
    }

    pub fn spaces(&self) -> &[SpaceSummary] {
        &self.spaces
    }

    fn set_state(&mut self, state: ConnectionState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.emit(ServerWorkspaceEvent::ConnectionChanged);
            cx.notify();
        }
    }

    fn set_space(&mut self, space: StoredSpace, generation: u64, cx: &mut Context<Self>) {
        let revision = space.revision;
        self.space = Some(space);
        self.generation = Some(generation);
        cx.emit(ServerWorkspaceEvent::SpaceChanged { revision });
        cx.notify();
    }

    /// A failed request on a dropped connection ends the connection.
    fn note_error(&mut self, error: &ClientError, cx: &mut Context<Self>) {
        if self.client.as_ref().is_some_and(|c| !c.is_connected()) {
            self.client = None;
            self.generation = None;
            self.set_state(ConnectionState::Failed(error.to_string()), cx);
        }
    }

    /// Ensure the daemon is reachable, claim the startup Space, list the Spaces
    /// and install the push sink. A no-op unless currently `Stopped` or
    /// `Failed`. The returned task delivers the pushes and follows the link:
    /// a lost host takes the Space with it, a returning one is claimed again.
    /// Keep it alive.
    pub(crate) fn connect(&mut self, restore: bool, cx: &mut Context<Self>) -> Task<()> {
        if matches!(
            self.state,
            ConnectionState::Starting | ConnectionState::Connected
        ) {
            return Task::ready(());
        }
        self.restore = restore;
        self.set_state(ConnectionState::Starting, cx);
        let data_dir = self.data_dir.clone();
        let scrollback = crate::terminal_settings(cx).detached_scrollback_lines();
        // Fixed for the process on the first connect (see `set_tied_to_app`).
        labonair_terminal_host::spawn::set_tied_to_app(
            labonair_settings::GeneralSettings::try_get(cx).map(|s| s.server_lifetime())
                == Some(labonair_settings::content::general::ServerLifetime::TiedToApp),
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Push>();
        let instance_id = self.instance_id;
        cx.spawn(async move |this, cx| {
            let sinks_tx = tx.clone();
            let connected = cx
                .background_executor()
                .spawn(async move {
                    let client = shared_client(&data_dir, scrollback, true)?;
                    let spaces_tx = sinks_tx.clone();
                    client.set_workspace_sink(std::sync::Arc::new(move |space, batch| {
                        let _ = sinks_tx.send(Push::Changed(space, batch));
                    }));
                    client.set_spaces_sink(std::sync::Arc::new(move |spaces| {
                        let _ = spaces_tx.send(Push::Spaces(spaces));
                    }));
                    claim(&client, instance_id, restore)
                })
                .await;
            let client = this
                .update(cx, |this, cx| {
                    this.apply_claim(connected, cx)
                        .then(|| this.client.clone())
                        .flatten()
                })
                .unwrap_or(None);
            let Some(client) = client else {
                return;
            };
            let mut link = client.link();
            // What changed between the claim and now is not lost.
            let _ = tx.send(Push::Link(link.borrow_and_update().clone()));
            let follower = cx.background_executor().spawn(async move {
                while link.changed().await.is_ok() {
                    let current = link.borrow_and_update().clone();
                    if tx.send(Push::Link(current)).is_err() {
                        return;
                    }
                }
            });
            while let Some(push) = rx.recv().await {
                let updated = this.update(cx, |this, cx| match push {
                    Push::Changed(space_id, batch) => this.on_push(space_id, batch, cx),
                    Push::Spaces(spaces) => this.on_spaces_push(spaces, cx),
                    Push::Link(link) => this.on_link(link, cx),
                });
                if updated.is_err() {
                    break;
                }
            }
            drop(follower);
        })
    }

    /// Take the result of a claim into the held state. `false` when it failed.
    fn apply_claim(&mut self, claimed: Result<Claimed, String>, cx: &mut Context<Self>) -> bool {
        match claimed {
            Ok(claimed) => {
                self.connection = Some(claimed.connection);
                self.client = Some(claimed.client);
                self.spaces = claimed.spaces;
                self.set_space(claimed.space, claimed.generation, cx);
                self.set_state(ConnectionState::Connected, cx);
                true
            }
            Err(message) => {
                self.set_state(ConnectionState::Failed(message), cx);
                false
            }
        }
    }

    /// Follow the link owner: a host that went away takes the lease with it, a
    /// new connection has to claim the Space again (leases are bound to one).
    fn on_link(&mut self, link: Link, cx: &mut Context<Self>) {
        match link {
            Link::Connected { generation, .. } => {
                if self.connection == Some(generation) || self.claiming == Some(generation) {
                    return;
                }
                let Some(client) = self.client.clone() else {
                    return;
                };
                self.claiming = Some(generation);
                self.set_state(ConnectionState::Starting, cx);
                let (instance_id, restore) = (self.instance_id, self.restore);
                cx.spawn(async move |this, cx| {
                    let claimed = cx
                        .background_executor()
                        .spawn(async move { claim(&client, instance_id, restore) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        // A newer connection or a lost host supersedes this claim.
                        if this.claiming != Some(generation) {
                            return;
                        }
                        this.claiming = None;
                        this.apply_claim(claimed, cx);
                    });
                })
                .detach();
            }
            Link::Starting => {
                self.generation = None;
                self.claiming = None;
                self.set_state(ConnectionState::Starting, cx);
            }
            other => {
                self.generation = None;
                self.connection = None;
                self.claiming = None;
                self.set_state(ConnectionState::Failed(other.describe()), cx);
            }
        }
    }

    /// The host's catalog changed: replace the list.
    fn on_spaces_push(&mut self, spaces: Vec<SpaceSummary>, cx: &mut Context<Self>) {
        if self.spaces != spaces {
            self.spaces = spaces;
            cx.emit(ServerWorkspaceEvent::SpacesChanged);
            cx.notify();
        }
    }

    fn on_push(&mut self, space_id: SpaceId, batch: ChangeBatch, cx: &mut Context<Self>) {
        let Some(space) = self.space.as_mut().filter(|s| s.id == space_id) else {
            return;
        };
        let before = space.revision;
        match apply_batch(space, &batch) {
            BatchOutcome::Applied => {
                if space.revision != before {
                    let revision = space.revision;
                    cx.emit(ServerWorkspaceEvent::SpaceChanged { revision });
                    cx.notify();
                }
            }
            BatchOutcome::NeedsSnapshot => self.reload(space_id, cx),
        }
    }

    /// Reload the held Space from the host; the new snapshot arrives as
    /// `SpaceChanged`.
    pub(crate) fn resync(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.space.as_ref().map(|s| s.id) {
            self.reload(id, cx);
        }
    }

    /// Reload the held Space from the host (re-joining it returns a snapshot).
    fn reload(&mut self, space_id: SpaceId, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { client.workspace_join(space_id) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((space, generation)) => this.set_space(space, generation, cx),
                Err(e) => this.note_error(&e, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Run one blocking request on the background executor; a failure on a
    /// dropped connection moves the service to `Failed`.
    fn request<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(HostClient) -> Result<T, ClientError> + Send + 'static,
        on_ok: impl FnOnce(&mut Self, &T, &mut Context<Self>) + 'static,
    ) -> Task<Result<T, String>> {
        let Some(client) = self.client.clone() else {
            return Task::ready(Err("not connected to the workspace host".into()));
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { call(client) })
                .await;
            let outcome = match &result {
                Ok(value) => this.update(cx, |this, cx| on_ok(this, value, cx)),
                Err(e) => this.update(cx, |this, cx| this.note_error(e, cx)),
            };
            outcome.map_err(|e| e.to_string())?;
            result.map_err(|e| e.to_string())
        })
    }

    fn held(&self) -> Result<(SpaceId, u64), String> {
        self.space
            .as_ref()
            .map(|s| (s.id, s.revision))
            .ok_or_else(|| "no Space is held".to_string())
    }

    /// Ask the host to commit `changes` in order, starting at the held
    /// snapshot's revision. Resolves with the last committed revision; the
    /// snapshot itself updates when the host's pushes arrive. A failure
    /// stops the chain, so a prefix may have been committed.
    pub(crate) fn apply_changes(
        &mut self,
        changes: Vec<WorkspaceChange>,
        cx: &mut Context<Self>,
    ) -> Task<Result<u64, ClientError>> {
        let Some(client) = self.client.clone() else {
            return Task::ready(Err(ClientError::NotConnected));
        };
        let (space_id, revision) = match self.held() {
            Ok(held) => held,
            Err(e) => return Task::ready(Err(ClientError::Host(e))),
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { apply_chain(&client, space_id, revision, changes) })
                .await;
            if let Err(e) = &result {
                this.update(cx, |this, cx| this.note_error(e, cx)).ok();
            }
            result
        })
    }

    /// What the quit path needs to commit the last changes and close the
    /// connection without the executor: the shared client and the held
    /// Space with its revision. Consumes nothing; see [`QuitHandle::finish`].
    pub(crate) fn quit_handle(&self) -> Option<QuitHandle> {
        let client = self.client.clone()?;
        let (space_id, revision) = self.held().ok()?;
        Some(QuitHandle {
            client,
            space_id,
            revision,
        })
    }

    /// Move the lease to the startup Space again after [`Self::leave`].
    pub(crate) fn claim_startup(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let instance_id = self.instance_id;
        let restore = self.restore;
        let task = self.request(
            cx,
            move |c| c.workspace_claim(instance_id, restore),
            |this, (space, generation), cx| this.set_space(space.clone(), *generation, cx),
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    /// Scrollback keys referenced by the stored tabs of every Space, without
    /// the tab `except` (space, tab).
    pub fn scrollback_keys(
        &mut self,
        except: Option<(SpaceId, TabId)>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<String>, String>> {
        self.request(
            cx,
            move |c| c.workspace_scrollback_keys(except),
            |_, _, _| {},
        )
    }

    /// Ask the host to apply a pane-tree intent to `tab_id` at the held
    /// snapshot's revision. Resolves with the committed revision; the
    /// snapshot itself updates when the host's push arrives.
    pub(crate) fn tree_intent(
        &mut self,
        tab_id: TabId,
        intent: TreeIntent,
        cx: &mut Context<Self>,
    ) -> Task<Result<u64, ClientError>> {
        let Some(client) = self.client.clone() else {
            return Task::ready(Err(ClientError::NotConnected));
        };
        let (space_id, revision) = match self.held() {
            Ok(held) => held,
            Err(e) => return Task::ready(Err(ClientError::Host(e))),
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    client
                        .workspace_tree_intent(space_id, tab_id, revision, intent)
                        .map(|committed| committed.revision)
                })
                .await;
            if let Err(e) = &result {
                this.update(cx, |this, cx| this.note_error(e, cx)).ok();
            }
            result
        })
    }

    /// Move the lease to `space_id`; the host's reply replaces the snapshot.
    pub(crate) fn join_space(
        &mut self,
        space_id: SpaceId,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let task = self.request(
            cx,
            move |c| c.workspace_join(space_id),
            |this, (space, generation), cx| this.set_space(space.clone(), *generation, cx),
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    /// Create an empty Space and move the lease to it.
    pub(crate) fn create_space(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let task = self.request(
            cx,
            |c| c.workspace_create_space(),
            |this, (space, generation), cx| this.set_space(space.clone(), *generation, cx),
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    pub(crate) fn list_spaces(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let task = self.request(
            cx,
            |c| c.workspace_list_spaces(),
            |this, spaces, cx| {
                this.spaces = spaces.clone();
                cx.emit(ServerWorkspaceEvent::SpacesChanged);
                cx.notify();
            },
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    pub(crate) fn reorder_space(
        &mut self,
        space_id: SpaceId,
        position: u32,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let task = self.request(
            cx,
            move |client| client.workspace_reorder_space(space_id, position),
            |this, spaces, cx| {
                if this.spaces != *spaces {
                    this.spaces = spaces.clone();
                    cx.emit(ServerWorkspaceEvent::SpacesChanged);
                    cx.notify();
                }
            },
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    pub(crate) fn move_tab(
        &mut self,
        source_space: SpaceId,
        destination_space: SpaceId,
        tab_id: TabId,
        position: u32,
        cx: &mut Context<Self>,
    ) -> Task<Result<u64, ClientError>> {
        let Some(client) = self.client.clone() else {
            return Task::ready(Err(ClientError::NotConnected));
        };
        let Some((held_space, revision)) = self.held().ok() else {
            return Task::ready(Err(ClientError::Host("no Space is held".into())));
        };
        if held_space != source_space {
            return Task::ready(Err(ClientError::Host(
                "the tab's source Space is not held".into(),
            )));
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    client
                        .workspace_move_tab(
                            source_space,
                            revision,
                            destination_space,
                            tab_id,
                            position,
                        )
                        .map(|(source, _)| source.revision)
                })
                .await;
            if let Err(error) = &result {
                this.update(cx, |this, cx| this.note_error(error, cx)).ok();
            }
            result
        })
    }

    /// Read any Space without joining it: no lease, nothing changes on the
    /// host. The held snapshot is untouched.
    pub fn read_space(
        &mut self,
        space_id: SpaceId,
        cx: &mut Context<Self>,
    ) -> Task<Result<StoredSpace, String>> {
        self.request(cx, move |c| c.workspace_read_space(space_id), |_, _, _| {})
    }

    /// Delete a Space this window does not hold. The host refuses a Space
    /// another window holds; the catalog update arrives as a push.
    pub(crate) fn delete_space(
        &mut self,
        space_id: SpaceId,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let task = self.request(
            cx,
            move |c| c.workspace_delete_space(space_id),
            |_, _, _| {},
        );
        cx.spawn(async move |_, _| task.await.map(|_| ()))
    }

    /// Release the lease; the held snapshot is dropped.
    pub(crate) fn leave(&mut self, cx: &mut Context<Self>) -> Task<Result<LeaveOutcome, String>> {
        self.request(
            cx,
            |c| c.workspace_leave(),
            |this, _, cx| {
                this.space = None;
                this.generation = None;
                cx.emit(ServerWorkspaceEvent::SpacesChanged);
                cx.notify();
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};
    use labonair_workspace_storage::{CommittedChange, StoredTab};
    use serde_json::json;

    fn tab() -> StoredTab {
        StoredTab {
            id: TabId::new(),
            payload: json!({}),
            scrollback_keys: Vec::new(),
        }
    }

    fn space() -> StoredSpace {
        StoredSpace {
            id: SpaceId::new(),
            name: "s".into(),
            identity: json!(null),
            revision: 0,
            last_used_sequence: 0,
            tabs: Vec::new(),
            participant_count: 1,
        }
    }

    fn batch(space: &StoredSpace, changes: Vec<WorkspaceChange>) -> ChangeBatch {
        let changes: Vec<_> = changes
            .into_iter()
            .enumerate()
            .map(|(i, change)| CommittedChange {
                space_id: space.id,
                revision: space.revision + 1 + i as u64,
                change,
            })
            .collect();
        ChangeBatch {
            current_revision: changes.last().map_or(space.revision, |c| c.revision),
            requires_snapshot: false,
            changes,
        }
    }

    #[test]
    fn stopped_screen_needs_a_down_server_and_no_tabs() {
        let failed = ConnectionState::Failed("gone".into());
        assert!(shows_stopped_screen(&ConnectionState::Stopped, false));
        assert!(shows_stopped_screen(&failed, false));
        assert!(
            !shows_stopped_screen(&failed, true),
            "tabs keep their panes"
        );
        assert!(!shows_stopped_screen(&ConnectionState::Starting, false));
        assert!(!shows_stopped_screen(&ConnectionState::Connected, false));
    }

    #[test]
    fn applies_every_change_kind() {
        let mut s = space();
        let (a, b) = (tab(), tab());
        let mut a2 = a.clone();
        a2.payload = json!({"x": 1});
        let b1 = batch(
            &s,
            vec![
                WorkspaceChange::AddTab {
                    tab: a.clone(),
                    position: 0,
                },
                WorkspaceChange::AddTab {
                    tab: b.clone(),
                    position: 9,
                },
                WorkspaceChange::MoveTab {
                    tab_id: b.id,
                    position: 0,
                },
                WorkspaceChange::UpdateTab { tab: a2.clone() },
                WorkspaceChange::RenameSpace { name: "n".into() },
                WorkspaceChange::SetIdentity {
                    identity: json!("i"),
                },
            ],
        );
        assert_eq!(apply_batch(&mut s, &b1), BatchOutcome::Applied);
        assert_eq!(s.revision, 6);
        assert_eq!(s.tabs, vec![b.clone(), a2]);
        assert_eq!((s.name.as_str(), &s.identity), ("n", &json!("i")));
        let b2 = batch(&s, vec![WorkspaceChange::RemoveTab { tab_id: b.id }]);
        assert_eq!(apply_batch(&mut s, &b2), BatchOutcome::Applied);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.revision, 7);
    }

    #[test]
    fn skips_stale_and_flags_gaps_and_snapshots() {
        let mut s = space();
        let b1 = batch(&s, vec![WorkspaceChange::RenameSpace { name: "x".into() }]);
        assert_eq!(apply_batch(&mut s, &b1), BatchOutcome::Applied);
        assert_eq!(apply_batch(&mut s, &b1), BatchOutcome::Applied);
        assert_eq!(s.revision, 1);
        let mut gap = batch(&s, vec![WorkspaceChange::RenameSpace { name: "y".into() }]);
        gap.changes[0].revision = 5;
        assert_eq!(apply_batch(&mut s, &gap), BatchOutcome::NeedsSnapshot);
        assert_eq!((s.revision, s.name.as_str()), (1, "x"));
        let mut snap = batch(&s, vec![]);
        snap.requires_snapshot = true;
        assert_eq!(apply_batch(&mut s, &snap), BatchOutcome::NeedsSnapshot);
    }

    #[gpui::test]
    fn push_updates_snapshot_and_emits(cx: &mut TestAppContext) {
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let s = space();
        let id = s.id;
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = events.clone();
        cx.update(|cx| {
            cx.subscribe(&entity, move |_, e: &ServerWorkspaceEvent, _| {
                sink.borrow_mut().push(e.clone())
            })
            .detach();
            entity.update(cx, |this, cx| this.set_space(s.clone(), 1, cx));
            let b = batch(&s, vec![WorkspaceChange::RenameSpace { name: "z".into() }]);
            entity.update(cx, |this, cx| this.on_push(id, b, cx));
            let other = batch(&s, vec![WorkspaceChange::RenameSpace { name: "q".into() }]);
            entity.update(cx, |this, cx| this.on_push(SpaceId::new(), other, cx));
        });
        cx.update(|cx| {
            let this = entity.read(cx);
            assert_eq!(this.space().map(|s| s.name.as_str()), Some("z"));
            assert_eq!(this.generation(), Some(1));
        });
        assert_eq!(
            *events.borrow(),
            vec![
                ServerWorkspaceEvent::SpaceChanged { revision: 0 },
                ServerWorkspaceEvent::SpaceChanged { revision: 1 },
            ]
        );
    }

    #[gpui::test]
    fn catalog_push_replaces_the_list_and_emits_once(cx: &mut TestAppContext) {
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = events.clone();
        let summary = SpaceSummary {
            id: SpaceId::new(),
            name: "s".into(),
            identity: json!(null),
            last_used_sequence: 1,
            participant_count: 0,
            tab_count: 2,
            revision: 3,
        };
        cx.update(|cx| {
            cx.subscribe(&entity, move |_, e: &ServerWorkspaceEvent, _| {
                sink.borrow_mut().push(e.clone())
            })
            .detach();
            for _ in 0..2 {
                let spaces = vec![summary.clone()];
                entity.update(cx, |this, cx| this.on_spaces_push(spaces, cx));
            }
            assert_eq!(entity.read(cx).spaces(), std::slice::from_ref(&summary));
        });
        assert_eq!(*events.borrow(), vec![ServerWorkspaceEvent::SpacesChanged]);
    }

    #[gpui::test]
    fn the_link_decides_the_connection_state(cx: &mut TestAppContext) {
        use labonair_terminal_host::protocol::Hello;
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = events.clone();
        cx.update(|cx| {
            cx.subscribe(&entity, move |_, e: &ServerWorkspaceEvent, _| {
                sink.borrow_mut().push(e.clone())
            })
            .detach();
            entity.update(cx, |this, _| {
                this.client = Some(HostClient::new(PathBuf::new(), Hello::current("t", None)));
                this.state = ConnectionState::Connected;
                this.connection = Some(1);
            });
            for _ in 0..2 {
                entity.update(cx, |this, cx| this.on_link(Link::Absent, cx));
            }
            let this = entity.read(cx);
            assert_eq!(
                this.state(),
                &ConnectionState::Failed(Link::Absent.describe())
            );
            assert_eq!(this.connection, None);
            entity.update(cx, |this, cx| this.on_link(Link::Starting, cx));
            assert_eq!(entity.read(cx).state(), &ConnectionState::Starting);
            assert!(!entity.read(cx).state().is_down());
        });
        assert_eq!(
            *events.borrow(),
            vec![
                ServerWorkspaceEvent::ConnectionChanged,
                ServerWorkspaceEvent::ConnectionChanged
            ]
        );
    }

    #[gpui::test]
    fn a_host_that_comes_back_after_starting_is_claimed_again(cx: &mut TestAppContext) {
        use labonair_terminal_host::client::DaemonInfo;
        use labonair_terminal_host::protocol::Hello;
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let host = || DaemonInfo {
            revision: 13,
            pid: 1,
            build_id: "t".into(),
            started_at: 1,
            helper_hash: None,
        };
        cx.update(|cx| {
            entity.update(cx, |this, _| {
                this.client = Some(HostClient::new(PathBuf::new(), Hello::current("t", None)));
                this.state = ConnectionState::Connected;
                this.connection = Some(1);
            });
            for link in [
                Link::Starting,
                Link::Connected {
                    host: host(),
                    generation: 2,
                },
            ] {
                entity.update(cx, |this, cx| this.on_link(link, cx));
            }
            let this = entity.read(cx);
            assert_eq!(
                this.claiming,
                Some(2),
                "a claim for the new connection runs"
            );
            assert_eq!(this.state(), &ConnectionState::Starting);
            entity.update(cx, |this, cx| {
                this.on_link(
                    Link::Connected {
                        host: host(),
                        generation: 2,
                    },
                    cx,
                )
            });
            entity.update(cx, |this, cx| this.on_link(Link::Absent, cx));
            assert_eq!(entity.read(cx).claiming, None);
        });
    }

    #[gpui::test]
    async fn reads_and_deletes_need_a_connection(cx: &mut TestAppContext) {
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let (read, deleted) = entity.update(cx, |this, cx| {
            (
                this.read_space(SpaceId::new(), cx),
                this.delete_space(SpaceId::new(), cx),
            )
        });
        assert!(read.await.is_err());
        assert!(deleted.await.is_err());
    }

    #[gpui::test]
    async fn changes_need_a_connection(cx: &mut TestAppContext) {
        let entity = cx.new(|_| ServerWorkspace::new(PathBuf::new()));
        let task = entity.update(cx, |this, cx| {
            this.set_space(space(), 1, cx);
            this.apply_changes(vec![WorkspaceChange::RenameSpace { name: "x".into() }], cx)
        });
        assert!(matches!(task.await, Err(ClientError::NotConnected)));
        entity.update(cx, |this, _| {
            assert_eq!(this.space().map(|s| s.revision), Some(0));
            assert!(this.quit_handle().is_none());
        });
    }
}
