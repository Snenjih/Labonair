// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::plan::{remote_tab_step, Reconcile, RemoteTabStep};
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
