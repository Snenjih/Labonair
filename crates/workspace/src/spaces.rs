// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Spaces: named, switchable groups of tabs.
//!
//! A *Space* is a named group of tabs plus the identity they share (Standalone or a
//! single Project root, see [`crate::context::WorkspaceIdentity`]);
//! exactly one Space is visible in the tab strip at a time, but the others'
//! tabs are not torn down — they simply aren't the ones [`crate::TabStore`]
//! is currently handing out to the tab-strip renderer. Terminal/SSH/editor
//! liveness already does not depend on tab visibility (see
//! `labonair_terminal::TerminalRegistry`'s own doc comment), so hiding a
//! Space's tabs costs nothing new.
//!
//! There is no such thing as an "ownerless" tab: every tab is created into
//! whichever Space is active at creation time (mirrors `TabStore`'s
//! `current_space`). The local [`SpaceId`] is only a process-local handle:
//! it is allocated once per shared id and never reassigned or reused
//! (ADR 0007). `DEFAULT_SPACE_ID` is the handle of the placeholder seeded at
//! process start, which the first claimed Space adopts; it has no special
//! status and can be closed like any other Space.

use crate::pane_kind::PaneKind;
use gpui::EventEmitter;

use crate::context::WorkspaceIdentity;

pub type SpaceId = u64;

/// Local handle of the placeholder Space seeded at process start (adopted by
/// the first claimed shared Space). Not permanent and not special.
pub const DEFAULT_SPACE_ID: SpaceId = 1;

/// Display row of a tab saved in a Space this window has not joined: it has no
/// live [`crate::tabs::Tab`] here until the Space is joined.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkedTab {
    pub shared_id: labonair_workspace_storage::TabId,
    pub panes: Vec<ParkedPane>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParkedPane {
    pub kind: PaneKind,
    pub ssh: bool,
}

/// One named group of tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub id: SpaceId,
    /// Stable Workspace-owned identity persisted across application processes.
    pub shared_id: labonair_workspace_storage::SpaceId,
    /// `false` when this window knows the Space summary but has not joined it.
    pub loaded: bool,
    /// `true` once the Space is known to exist in the shared catalog. Spaces
    /// created locally and not yet persisted are never dropped by a catalog
    /// poll.
    pub in_catalog: bool,
    pub participants: u32,
    pub shared_tab_count: u32,
    /// Saved tabs from the shared store; only meaningful while `!loaded`.
    pub parked_tabs: Vec<ParkedTab>,
    pub name: String,
    pub identity: WorkspaceIdentity,
    /// Which tab to reactivate when switching back into this space. `None`
    /// once the space has no tabs left.
    pub last_active_tab: Option<u64>,
}

/// Emitted whenever the active space changes.
pub struct ActiveSpaceChanged(pub SpaceId);

/// The single source of truth for the set of spaces and which one is active.
pub struct SpaceStore {
    spaces: Vec<Space>,
    active_id: SpaceId,
    next_id: SpaceId,
}

impl EventEmitter<ActiveSpaceChanged> for SpaceStore {}

impl Default for SpaceStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SpaceStore {
    /// Seeds the permanent `Default` space (Standalone identity) and makes it
    /// active — this is today's implicit single workspace, unchanged.
    pub fn new() -> Self {
        Self {
            spaces: vec![Space {
                id: DEFAULT_SPACE_ID,
                shared_id: labonair_workspace_storage::SpaceId::new(),
                loaded: true,
                in_catalog: false,
                participants: 1,
                shared_tab_count: 0,
                parked_tabs: Vec::new(),
                name: "Default".to_string(),
                identity: WorkspaceIdentity::Standalone,
                last_active_tab: None,
            }],
            active_id: DEFAULT_SPACE_ID,
            next_id: DEFAULT_SPACE_ID + 1,
        }
    }

    pub fn spaces(&self) -> &[Space] {
        &self.spaces
    }

    pub fn active_id(&self) -> SpaceId {
        self.active_id
    }

    pub fn active(&self) -> Option<&Space> {
        self.get(self.active_id)
    }

    pub fn get(&self, id: SpaceId) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    pub fn len(&self) -> usize {
        self.spaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty()
    }

    /// Create a new space and return its id. Does not switch to it — the
    /// caller (`Workspace::create_space_from_project` /
    /// `create_space_standalone`) does that as a separate, explicit step.
    pub(crate) fn create(
        &mut self,
        name: impl Into<String>,
        identity: WorkspaceIdentity,
        cx: &mut gpui::Context<Self>,
    ) -> SpaceId {
        let id = self.next_id;
        self.next_id += 1;
        self.spaces.push(Space {
            id,
            shared_id: labonair_workspace_storage::SpaceId::new(),
            loaded: false,
            in_catalog: false,
            participants: 0,
            shared_tab_count: 0,
            parked_tabs: Vec::new(),
            name: name.into(),
            identity,
            last_active_tab: None,
        });
        cx.notify();
        id
    }

    /// Re-create the seeded snapshot-restore shape used at startup: replaces
    /// the seeded Default space's name/identity in place (keeping
    /// `DEFAULT_SPACE_ID`) rather than creating a second space, or creates a
    /// fresh space for every subsequent snapshot entry. Returns the id the
    /// entry ended up at.
    pub(crate) fn restore_entry(
        &mut self,
        is_first: bool,
        shared_id: labonair_workspace_storage::SpaceId,
        name: String,
        identity: WorkspaceIdentity,
        cx: &mut gpui::Context<Self>,
    ) -> SpaceId {
        if is_first {
            if let Some(default) = self.spaces.iter_mut().find(|s| s.id == DEFAULT_SPACE_ID) {
                default.shared_id = shared_id;
                default.loaded = true;
                default.in_catalog = true;
                default.name = name;
                default.identity = identity;
            }
            cx.notify();
            DEFAULT_SPACE_ID
        } else {
            let id = self.next_id;
            self.next_id += 1;
            self.spaces.push(Space {
                id,
                shared_id,
                loaded: true,
                in_catalog: true,
                participants: 1,
                shared_tab_count: 0,
                parked_tabs: Vec::new(),
                name,
                identity,
                last_active_tab: None,
            });
            cx.notify();
            id
        }
    }

    /// Record every Space's saved tabs, so unjoined Spaces can list them.
    pub(crate) fn set_stored_tabs(
        &mut self,
        stored: &[labonair_workspace_storage::StoredSpace],
        cx: &mut gpui::Context<Self>,
    ) {
        let mut changed = false;
        for space in &mut self.spaces {
            let Some(saved) = stored.iter().find(|s| s.id == space.shared_id) else {
                continue;
            };
            let parked: Vec<_> = saved
                .tabs
                .iter()
                .filter_map(crate::shared_session::parked_tab)
                .collect();
            if space.parked_tabs != parked {
                space.parked_tabs = parked;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Give a Space created here the identity the server assigned to it.
    pub(crate) fn rebind_shared(
        &mut self,
        id: SpaceId,
        shared_id: labonair_workspace_storage::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self.spaces.iter_mut().find(|space| space.id == id) {
            space.shared_id = shared_id;
            cx.notify();
        }
    }

    pub fn find_shared(&self, id: labonair_workspace_storage::SpaceId) -> Option<&Space> {
        self.spaces.iter().find(|space| space.shared_id == id)
    }

    /// Build the local list from the process-safe Workspace catalog. Local
    /// ids are keyed by shared id: a known Space keeps its id, the claimed
    /// Space adopts the seeded placeholder's, any other new Space gets a fresh
    /// one. Ids are never reassigned by catalog position. Only the claimed
    /// Space is marked loaded; the others require an explicit join.
    pub(crate) fn hydrate_shared(
        &mut self,
        summaries: &[labonair_workspace_storage::SpaceSummary],
        active: labonair_workspace_storage::SpaceId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<SpaceId> {
        let old = std::mem::take(&mut self.spaces);
        let mut placeholder = old
            .iter()
            .any(|s| s.id == DEFAULT_SPACE_ID && !s.in_catalog)
            .then_some(DEFAULT_SPACE_ID);
        let mut next_id = self.next_id;
        self.spaces = summaries
            .iter()
            .map(|summary| {
                let id = old
                    .iter()
                    .find(|space| space.shared_id == summary.id)
                    .map(|space| space.id)
                    .or_else(|| {
                        if summary.id == active {
                            placeholder.take()
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| {
                        let id = next_id;
                        next_id = next_id.saturating_add(1);
                        id
                    });
                Space {
                    id,
                    shared_id: summary.id,
                    loaded: summary.id == active,
                    in_catalog: true,
                    participants: summary.participant_count,
                    shared_tab_count: summary.tab_count,
                    parked_tabs: Vec::new(),
                    name: summary.name.clone(),
                    identity: serde_json::from_value(summary.identity.clone())
                        .unwrap_or(WorkspaceIdentity::Standalone),
                    last_active_tab: None,
                }
            })
            .collect();
        self.next_id = next_id;
        let active_id = self
            .spaces
            .iter()
            .find(|space| space.shared_id == active)
            .map(|space| space.id);
        if let Some(id) = active_id {
            self.active_id = id;
            cx.emit(ActiveSpaceChanged(id));
        }
        cx.notify();
        active_id
    }

    pub(crate) fn update_shared_summary(
        &mut self,
        summary: &labonair_workspace_storage::SpaceSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self
            .spaces
            .iter_mut()
            .find(|space| space.shared_id == summary.id)
        {
            space.name.clone_from(&summary.name);
            space.identity = serde_json::from_value(summary.identity.clone())
                .unwrap_or(WorkspaceIdentity::Standalone);
            space.participants = summary.participant_count;
            space.shared_tab_count = summary.tab_count;
            cx.notify();
        }
    }

    pub(crate) fn upsert_shared_summary(
        &mut self,
        summary: &labonair_workspace_storage::SpaceSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self
            .spaces
            .iter_mut()
            .find(|space| space.shared_id == summary.id)
        {
            space.name.clone_from(&summary.name);
            space.identity = serde_json::from_value(summary.identity.clone())
                .unwrap_or(WorkspaceIdentity::Standalone);
            space.in_catalog = true;
            space.participants = summary.participant_count;
            space.shared_tab_count = summary.tab_count;
        } else {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            self.spaces.push(Space {
                id,
                shared_id: summary.id,
                loaded: false,
                in_catalog: true,
                participants: summary.participant_count,
                shared_tab_count: summary.tab_count,
                parked_tabs: Vec::new(),
                name: summary.name.clone(),
                identity: serde_json::from_value(summary.identity.clone())
                    .unwrap_or(WorkspaceIdentity::Standalone),
                last_active_tab: None,
            });
        }
        cx.notify();
    }

    pub(crate) fn set_shared_loaded(
        &mut self,
        id: labonair_workspace_storage::SpaceId,
        loaded: bool,
        participants: u32,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self.spaces.iter_mut().find(|space| space.shared_id == id) {
            space.loaded = loaded;
            space.participants = participants;
            cx.notify();
        }
    }

    /// Whether the catalog differs from what is known locally: a catalogued
    /// Space vanished, or a summary is new or differs. Spaces not yet
    /// persisted (`in_catalog == false`) do not count.
    pub fn shared_catalog_changed(
        &self,
        summaries: &[labonair_workspace_storage::SpaceSummary],
    ) -> bool {
        self.spaces
            .iter()
            .any(|space| space.in_catalog && !summaries.iter().any(|s| s.id == space.shared_id))
            || summaries.iter().any(|summary| {
                self.spaces
                    .iter()
                    .find(|space| space.shared_id == summary.id)
                    .is_none_or(|space| {
                        space.name != summary.name
                            || space.participants != summary.participant_count
                            || space.shared_tab_count != summary.tab_count
                            || serde_json::to_value(&space.identity).ok().as_ref()
                                != Some(&summary.identity)
                    })
            })
    }

    /// Reconcile with the catalog: upsert every summary and drop catalogued
    /// Spaces that no longer exist (deleted elsewhere). Returns the dropped
    /// ones so the caller can tear down any tabs; they are never resurrected.
    pub(crate) fn sync_catalog(
        &mut self,
        summaries: &[labonair_workspace_storage::SpaceSummary],
        cx: &mut gpui::Context<Self>,
    ) -> Vec<Space> {
        for summary in summaries {
            self.upsert_shared_summary(summary, cx);
        }
        let (kept, removed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.spaces)
            .into_iter()
            .partition(|space| {
                !space.in_catalog || summaries.iter().any(|s| s.id == space.shared_id)
            });
        self.spaces = kept;
        let positions = summaries
            .iter()
            .enumerate()
            .map(|(index, summary)| (summary.id, index))
            .collect::<std::collections::HashMap<_, _>>();
        self.spaces.sort_by_key(|space| {
            positions
                .get(&space.shared_id)
                .copied()
                .unwrap_or(usize::MAX)
        });
        if !removed.is_empty() {
            self.ensure_active_exists();
            cx.notify();
        }
        removed
    }

    /// After a removal, never leave `active_id` pointing at a missing Space.
    fn ensure_active_exists(&mut self) {
        if !self.spaces.iter().any(|s| s.id == self.active_id) {
            if let Some(first) = self.spaces.first() {
                self.active_id = first.id;
            }
        }
    }

    pub(crate) fn rename(
        &mut self,
        id: SpaceId,
        name: impl Into<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == id) {
            space.name = name.into();
            cx.notify();
        }
    }

    pub(crate) fn set_identity(
        &mut self,
        id: SpaceId,
        identity: WorkspaceIdentity,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == id) {
            space.identity = identity;
            cx.notify();
        }
    }

    /// Make `id` the active space (no-op if unknown or already active).
    pub(crate) fn set_active(&mut self, id: SpaceId, cx: &mut gpui::Context<Self>) {
        if self.active_id == id || !self.spaces.iter().any(|s| s.id == id) {
            return;
        }
        self.active_id = id;
        cx.emit(ActiveSpaceChanged(id));
        cx.notify();
    }

    pub(crate) fn record_last_active_tab(&mut self, id: SpaceId, tab_id: Option<u64>) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == id) {
            space.last_active_tab = tab_id;
        }
    }

    /// Remember `outgoing_tab` for `outgoing`, activate `target`, and return
    /// the tab to resume there. Read after recording: with `outgoing ==
    /// target` (startup) the just-recorded tab is the one to keep.
    pub(crate) fn switch_recording(
        &mut self,
        outgoing: SpaceId,
        outgoing_tab: Option<u64>,
        target: SpaceId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<u64> {
        self.record_last_active_tab(outgoing, outgoing_tab);
        self.set_active(target, cx);
        self.get(target)?.last_active_tab
    }

    /// Remove a space from the local list (any Space, including the first).
    /// Returns it so the caller can tear down its tabs. Ids are not reused.
    pub(crate) fn close(&mut self, id: SpaceId, cx: &mut gpui::Context<Self>) -> Option<Space> {
        let idx = self.spaces.iter().position(|s| s.id == id)?;
        let removed = self.spaces.remove(idx);
        self.ensure_active_exists();
        cx.notify();
        Some(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn seeds_one_permanent_default_space(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, _| {
                assert_eq!(s.len(), 1);
                assert_eq!(s.active_id(), DEFAULT_SPACE_ID);
                assert_eq!(s.active().unwrap().name, "Default");
                assert_eq!(s.active().unwrap().identity, WorkspaceIdentity::Standalone);
            });
        });
    }

    #[gpui::test]
    fn create_and_switch(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let id = s.create("Work", WorkspaceIdentity::project("/repo"), cx);
                assert_eq!(s.len(), 2);
                assert_eq!(s.active_id(), DEFAULT_SPACE_ID, "create does not switch");

                s.set_active(id, cx);
                assert_eq!(s.active_id(), id);
                assert_eq!(s.active().unwrap().name, "Work");
            });
        });
    }

    #[gpui::test]
    fn closing_a_space_removes_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let id = s.create("Scratch", WorkspaceIdentity::Standalone, cx);
                let removed = s.close(id, cx).unwrap();
                assert_eq!(removed.name, "Scratch");
                assert_eq!(s.len(), 1);
            });
        });
    }

    #[gpui::test]
    fn last_active_tab_round_trips(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, _| {
                assert_eq!(s.get(DEFAULT_SPACE_ID).unwrap().last_active_tab, None);
                s.record_last_active_tab(DEFAULT_SPACE_ID, Some(42));
                assert_eq!(s.get(DEFAULT_SPACE_ID).unwrap().last_active_tab, Some(42));
            });
        });
    }

    #[gpui::test]
    fn switching_to_the_active_space_keeps_its_active_tab(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let resumed = s.switch_recording(DEFAULT_SPACE_ID, Some(7), DEFAULT_SPACE_ID, cx);
                assert_eq!(resumed, Some(7));
            });
        });
    }

    #[gpui::test]
    fn rename_and_retarget(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                s.rename(DEFAULT_SPACE_ID, "Renamed", cx);
                assert_eq!(s.get(DEFAULT_SPACE_ID).unwrap().name, "Renamed");

                s.set_identity(DEFAULT_SPACE_ID, WorkspaceIdentity::project("/x"), cx);
                assert_eq!(
                    s.get(DEFAULT_SPACE_ID).unwrap().identity,
                    WorkspaceIdentity::project("/x")
                );
            });
        });
    }

    #[gpui::test]
    fn restore_entry_reuses_default_id_for_first(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let first = s.restore_entry(
                    true,
                    labonair_workspace_storage::SpaceId::new(),
                    "Restored".into(),
                    WorkspaceIdentity::project("/a"),
                    cx,
                );
                assert_eq!(first, DEFAULT_SPACE_ID);
                assert_eq!(s.len(), 1);

                let second = s.restore_entry(
                    false,
                    labonair_workspace_storage::SpaceId::new(),
                    "Second".into(),
                    WorkspaceIdentity::Standalone,
                    cx,
                );
                assert_ne!(second, DEFAULT_SPACE_ID);
                assert_eq!(s.len(), 2);
            });
        });
    }

    fn summary(
        id: labonair_workspace_storage::SpaceId,
        name: &str,
    ) -> labonair_workspace_storage::SpaceSummary {
        labonair_workspace_storage::SpaceSummary {
            id,
            name: name.into(),
            identity: serde_json::to_value(WorkspaceIdentity::Standalone).unwrap(),
            last_used_sequence: 0,
            participant_count: 1,
            tab_count: 0,
            revision: 0,
        }
    }

    #[gpui::test]
    fn local_ids_stay_stable_when_the_catalog_changes(cx: &mut TestAppContext) {
        use labonair_workspace_storage::SpaceId as Shared;
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let (a, b, c) = (Shared::new(), Shared::new(), Shared::new());
                s.hydrate_shared(&[summary(a, "A"), summary(b, "B")], b, cx);
                let id_a = s.find_shared(a).unwrap().id;
                let id_b = s.find_shared(b).unwrap().id;
                // The claimed Space adopts the seeded placeholder id.
                assert_eq!(id_b, DEFAULT_SPACE_ID);

                // A new Space sorts first (most recent) and A disappears.
                s.hydrate_shared(&[summary(c, "C"), summary(b, "B")], b, cx);
                assert_eq!(s.find_shared(b).unwrap().id, id_b);
                let id_c = s.find_shared(c).unwrap().id;
                assert_ne!(id_c, id_a, "ids are never reassigned");
                assert_ne!(id_c, id_b);
                s.sync_catalog(&[summary(c, "C"), summary(b, "B")], cx);
                assert_eq!(
                    s.spaces()
                        .iter()
                        .map(|space| space.shared_id)
                        .collect::<Vec<_>>(),
                    [c, b]
                );
                assert_eq!(s.active_id(), id_b);
            });
        });
    }

    #[gpui::test]
    fn unjoined_spaces_list_their_saved_tabs(cx: &mut TestAppContext) {
        use labonair_workspace_storage::{SpaceId as Shared, StoredSpace, StoredTab, TabId};
        let tab = |title: Option<&str>, kind: &str, state: serde_json::Value| StoredTab {
            id: TabId::new(),
            payload: serde_json::json!({"title": title, "tree": {"root": {
                "type": "pane", "id": 1, "kind": kind, "state": state}}}),
            scrollback_keys: Vec::new(),
        };
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let (a, b) = (Shared::new(), Shared::new());
                s.hydrate_shared(&[summary(a, "A"), summary(b, "B")], a, cx);
                s.set_stored_tabs(
                    &[StoredSpace {
                        id: b,
                        name: "B".into(),
                        identity: serde_json::Value::Null,
                        revision: 1,
                        last_used_sequence: 0,
                        participant_count: 0,
                        tabs: vec![
                            tab(
                                Some("logs"),
                                "terminal",
                                serde_json::json!({"kind": "local"}),
                            ),
                            tab(
                                None,
                                "terminal",
                                serde_json::json!({"kind": "local", "cwd": "/x/app"}),
                            ),
                            tab(None, "editor", serde_json::json!({"path": "/x/main.rs"})),
                        ],
                    }],
                    cx,
                );
                let other = s.find_shared(b).unwrap();
                assert!(!other.loaded);
                let labels: Vec<_> = other.parked_tabs.iter().map(|t| t.label.as_str()).collect();
                assert_eq!(labels, ["logs", "app", "main.rs"]);
                assert_eq!(other.parked_tabs[2].panes[0].kind, PaneKind::Editor);
            });
        });
    }

    #[gpui::test]
    fn catalog_diff_compares_shared_ids_not_lengths(cx: &mut TestAppContext) {
        use labonair_workspace_storage::SpaceId as Shared;
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let (a, b, c) = (Shared::new(), Shared::new(), Shared::new());
                let cat = [summary(a, "A"), summary(b, "B")];
                s.hydrate_shared(&cat, a, cx);
                assert!(!s.shared_catalog_changed(&cat));
                // A local Space that is not persisted yet is no catalog change.
                s.create("Pending", WorkspaceIdentity::Standalone, cx);
                assert!(!s.shared_catalog_changed(&cat));
                // Same length, different member.
                assert!(s.shared_catalog_changed(&[summary(a, "A"), summary(c, "C")]));
                // A Space vanished.
                assert!(s.shared_catalog_changed(&[summary(a, "A")]));
            });
        });
    }

    #[gpui::test]
    fn sync_catalog_removes_vanished_spaces_but_keeps_unpersisted_ones(cx: &mut TestAppContext) {
        use labonair_workspace_storage::SpaceId as Shared;
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let (a, b) = (Shared::new(), Shared::new());
                s.hydrate_shared(&[summary(a, "A"), summary(b, "B")], a, cx);
                // Created locally, not yet persisted: a catalog poll must not drop it.
                let pending = s.create("New", WorkspaceIdentity::Standalone, cx);

                let removed = s.sync_catalog(&[summary(a, "A")], cx);
                assert_eq!(removed.len(), 1);
                assert_eq!(removed[0].shared_id, b);
                assert!(s.get(pending).is_some());
                assert!(s.find_shared(b).is_none());
                // Not resurrected by a later identical poll.
                assert!(!s.shared_catalog_changed(&[summary(a, "A")]));
                s.sync_catalog(&[summary(a, "A")], cx);
                assert!(s.find_shared(b).is_none());
            });
        });
    }

    #[gpui::test]
    fn the_first_space_can_be_closed_and_its_id_is_not_reused(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = cx.new(|_| SpaceStore::new());
            store.update(cx, |s, cx| {
                let other = s.create("Other", WorkspaceIdentity::Standalone, cx);
                assert!(s.close(DEFAULT_SPACE_ID, cx).is_some());
                let fresh = s.create("Fresh", WorkspaceIdentity::Standalone, cx);
                assert_ne!(fresh, DEFAULT_SPACE_ID);
                assert_ne!(fresh, other);
            });
        });
    }
}
