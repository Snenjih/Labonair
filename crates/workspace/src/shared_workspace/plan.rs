// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure planning for the held Space: the changes that turn the stored
//! snapshot into the open tabs and the reconciliation of the open tabs with a
//! push from the server.

use std::collections::{HashMap, HashSet};

use crate::tab_intents::meta_only_change;
use labonair_workspace_storage::{
    SpaceId, SpaceSummary, StoredSpace, StoredTab, TabId, WorkspaceChange,
};

/// What this window last sent to the server, until the server's pushes have
/// caught up. A push equal to it is the echo of this window's own change.
#[derive(Default)]
pub(crate) struct SentState {
    pub(super) tabs: HashMap<TabId, StoredTab>,
    pub(super) order: Option<Vec<TabId>>,
    pub(super) name: Option<String>,
    pub(super) identity: Option<serde_json::Value>,
}

impl SentState {
    pub(super) fn record(local: &LocalSpace) -> Self {
        Self {
            tabs: local.tabs.iter().map(|t| (t.id, t.clone())).collect(),
            order: Some(local.tabs.iter().map(|t| t.id).collect()),
            name: Some(local.name.clone()),
            identity: Some(local.identity.clone()),
        }
    }
}

/// The open tabs of the held Space as they would be stored.
pub(crate) struct LocalSpace {
    pub(super) name: String,
    pub(super) identity: serde_json::Value,
    pub(super) tabs: Vec<StoredTab>,
}

/// The changes that turn `base` into `local`.
pub(super) fn plan_changes(base: &StoredSpace, local: &LocalSpace) -> Vec<WorkspaceChange> {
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
pub(super) enum RemoteTabStep {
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
pub(super) fn remote_tab_step(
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
pub(super) struct Reconcile {
    /// Open tabs the server no longer has.
    pub(super) close: Vec<TabId>,
    /// Server tabs to restore, in server order; `true` replaces an open tab.
    pub(super) restore: Vec<(TabId, bool)>,
    /// Open tabs whose title or pin state changed on the server.
    pub(super) meta: Vec<TabId>,
    /// Replaced tabs that also had local edits which were not sent yet.
    pub(super) edited: Vec<TabId>,
}

/// `local`: every open tab of the Space with its capture (`None` when it
/// cannot be captured, which replaces it).
pub(super) fn reconcile(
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

pub(super) fn summary_of(space: &StoredSpace) -> SpaceSummary {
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
pub(super) fn stale_reads(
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

pub(super) fn merge_unopened_tabs(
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
