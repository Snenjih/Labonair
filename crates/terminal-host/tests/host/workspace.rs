use super::*;
use labonair_workspace_storage::{SpaceId, StoredTab, TabId, WorkspaceChange, WorkspaceInstanceId};

async fn claim(client: &mut Client, req_id: u64) -> (labonair_workspace_storage::StoredSpace, u64) {
    client
        .send(Message::WorkspaceClaim {
            req_id,
            instance_id: WorkspaceInstanceId::new(),
            restore: true,
        })
        .await;
    match client
        .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await
    {
        Message::WorkspaceClaimed {
            space, generation, ..
        } => (space, generation),
        other => panic!("unexpected {other:?}"),
    }
}

fn add_tab() -> WorkspaceChange {
    WorkspaceChange::AddTab {
        tab: StoredTab {
            id: TabId::new(),
            payload: serde_json::json!({"k": "v"}),
            scrollback_keys: Vec::new(),
        },
        position: 0,
    }
}

async fn apply(client: &mut Client, req_id: u64, space: SpaceId, rev: u64) {
    client
        .send(Message::WorkspaceApply {
            req_id,
            space_id: space,
            expected_revision: rev,
            change: add_tab(),
        })
        .await;
}

async fn spaces(client: &mut Client, req_id: u64) -> Vec<labonair_workspace_storage::SpaceSummary> {
    client.send(Message::WorkspaceListSpaces { req_id }).await;
    match client
        .wait_msg(|m| matches!(m, Message::WorkspaceSpaces { .. }))
        .await
    {
        Message::WorkspaceSpaces { spaces, .. } => spaces,
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn space_reorder_is_persisted_and_broadcast_to_lease_holders() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    claim(&mut a, 1).await;
    claim(&mut b, 2).await;

    let before = spaces(&mut a, 3).await;
    assert_eq!(before.len(), 2);
    let first = before[0].id;
    let second = before[1].id;
    a.send(Message::WorkspaceReorderSpace {
        req_id: 4,
        space_id: first,
        position: 1,
    })
    .await;
    let reordered = match a
        .wait_msg(|message| matches!(message, Message::WorkspaceSpaces { req_id: 4, .. }))
        .await
    {
        Message::WorkspaceSpaces { spaces, .. } => spaces,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(
        reordered.iter().map(|space| space.id).collect::<Vec<_>>(),
        [second, first]
    );
    let pushed = catalog_push(&mut b, |spaces| {
        spaces.iter().map(|space| space.id).collect::<Vec<_>>() == [second, first]
    })
    .await;
    assert_eq!(pushed, reordered);
    host.shutdown().await;
}

async fn expect_error(client: &mut Client, kind: ErrorKind) {
    let message = client
        .wait_msg(|m| matches!(m, Message::Error { .. }))
        .await;
    assert!(matches!(message, Message::Error { kind: got, .. } if got == kind));
}

#[tokio::test]
async fn claim_on_empty_store_creates_default_space() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    assert_eq!(space.name, "Default");
    assert_eq!(space.participant_count, 1);
    host.shutdown().await;
}

#[tokio::test]
async fn applied_change_is_pushed_to_every_lease_holder() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    claim(&mut b, 1).await;
    b.send(Message::WorkspaceJoin {
        req_id: 2,
        space_id: space.id,
    })
    .await;
    b.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await;

    apply(&mut a, 3, space.id, space.revision).await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    for client in [&mut a, &mut b] {
        let pushed = client
            .wait_msg(|m| matches!(m, Message::WorkspaceChanged { .. }))
            .await;
        let Message::WorkspaceChanged { space_id, batch } = pushed else {
            unreachable!()
        };
        assert_eq!(space_id, space.id);
        assert_eq!(batch.changes.len(), 1);
        assert!(matches!(
            batch.changes[0].change,
            WorkspaceChange::AddTab { .. }
        ));
    }
    host.shutdown().await;
}

#[tokio::test]
async fn scrollback_refs_list_keys_and_ignore_the_excepted_tab() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    let tab_id = TabId::new();
    let tab = StoredTab {
        id: tab_id,
        payload: serde_json::json!({}),
        scrollback_keys: vec!["pane-a".into()],
    };
    a.send(Message::WorkspaceApply {
        req_id: 2,
        space_id: space.id,
        expected_revision: space.revision,
        change: WorkspaceChange::AddTab { tab, position: 0 },
    })
    .await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    for (req_id, except, expected) in [
        (3, None, vec!["pane-a".to_string()]),
        (4, Some((space.id, tab_id)), Vec::new()),
        (
            5,
            Some((space.id, TabId::new())),
            vec!["pane-a".to_string()],
        ),
    ] {
        a.send(Message::WorkspaceScrollbackRefs { req_id, except })
            .await;
        let reply = a
            .wait_msg(|m| matches!(m, Message::WorkspaceScrollbackKeys { .. }))
            .await;
        assert!(matches!(
            reply,
            Message::WorkspaceScrollbackKeys { keys, .. } if keys == expected
        ));
    }
    host.shutdown().await;
}

#[tokio::test]
async fn stale_revision_is_a_typed_conflict() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    apply(&mut a, 2, space.id, space.revision + 5).await;
    expect_error(&mut a, ErrorKind::WorkspaceConflict).await;
    host.shutdown().await;
}

/// Wait for a `WorkspaceSpacesChanged` push whose list satisfies `pred`.
async fn catalog_push(
    client: &mut Client,
    pred: impl Fn(&[labonair_workspace_storage::SpaceSummary]) -> bool,
) -> Vec<labonair_workspace_storage::SpaceSummary> {
    timeout(WAIT, async {
        loop {
            let Message::WorkspaceSpacesChanged { spaces } = client
                .wait_msg(|m| matches!(m, Message::WorkspaceSpacesChanged { .. }))
                .await
            else {
                unreachable!()
            };
            if pred(&spaces) {
                return spaces;
            }
        }
    })
    .await
    .expect("no matching catalog push")
}

#[tokio::test]
async fn read_space_needs_no_lease_and_changes_nothing() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    apply(&mut a, 2, space.id, space.revision).await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    for req_id in [3, 4] {
        b.send(Message::WorkspaceReadSpace {
            req_id,
            space_id: space.id,
        })
        .await;
        let Message::WorkspaceClaimed {
            space: read,
            generation,
            ..
        } = b
            .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await
        else {
            unreachable!()
        };
        assert_eq!((read.revision, read.tabs.len(), generation), (1, 1, 0));
        assert_eq!(read.participant_count, 1);
        assert_eq!(read.last_used_sequence, space.last_used_sequence);
    }
    let listed = spaces(&mut b, 5).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].participant_count, 1);
    b.send(Message::WorkspaceReadSpace {
        req_id: 6,
        space_id: SpaceId::new(),
    })
    .await;
    expect_error(&mut b, ErrorKind::WorkspaceSpaceNotFound).await;
    host.shutdown().await;
}

#[tokio::test]
async fn delete_space_removes_any_space_even_when_others_hold_it() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (first, _) = claim(&mut a, 1).await;
    claim(&mut b, 1).await;
    a.send(Message::WorkspaceCreateSpace { req_id: 2 }).await;
    let Message::WorkspaceClaimed { space: second, .. } = a
        .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await
    else {
        unreachable!()
    };
    a.send(Message::WorkspaceJoin {
        req_id: 3,
        space_id: first.id,
    })
    .await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await;
    b.send(Message::WorkspaceDeleteSpace {
        req_id: 4,
        space_id: first.id,
    })
    .await;
    b.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
        .await;
    a.send(Message::WorkspaceDeleteSpace {
        req_id: 5,
        space_id: second.id,
    })
    .await;
    expect_error(&mut a, ErrorKind::WorkspaceLeaseLost).await;
    let mut c = host.client().await;
    c.send(Message::WorkspaceDeleteSpace {
        req_id: 1,
        space_id: second.id,
    })
    .await;
    expect_error(&mut c, ErrorKind::WorkspaceLeaseLost).await;
    b.send(Message::WorkspaceDeleteSpace {
        req_id: 6,
        space_id: second.id,
    })
    .await;
    let left = b
        .wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
        .await;
    assert!(matches!(
        left,
        Message::WorkspaceLeft {
            outcome: labonair_workspace_storage::LeaveOutcome::Deleted,
            ..
        }
    ));
    let remaining = spaces(&mut b, 7).await;
    assert!(remaining.iter().all(|s| s.id != second.id));
    assert!(remaining.iter().all(|s| s.id != first.id));
    host.shutdown().await;
}

#[tokio::test]
async fn catalog_changes_are_pushed_to_lease_holders() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    claim(&mut a, 1).await;
    claim(&mut b, 1).await;
    catalog_push(&mut a, |s| {
        s.iter().map(|s| s.participant_count).sum::<u32>() == 2
    })
    .await;
    b.send(Message::WorkspaceCreateSpace { req_id: 2 }).await;
    let Message::WorkspaceClaimed { space: second, .. } = b
        .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await
    else {
        unreachable!()
    };
    catalog_push(&mut a, |s| s.iter().any(|s| s.id == second.id)).await;
    apply(&mut b, 3, second.id, second.revision).await;
    let pushed = catalog_push(&mut a, |s| s.iter().any(|s| s.tab_count == 1)).await;
    assert_eq!(
        pushed.iter().find(|s| s.id == second.id).unwrap().revision,
        1
    );
    b.send(Message::WorkspaceApply {
        req_id: 4,
        space_id: second.id,
        expected_revision: 1,
        change: WorkspaceChange::RenameSpace {
            name: "Renamed".into(),
        },
    })
    .await;
    catalog_push(&mut a, |s| s.iter().any(|s| s.name == "Renamed")).await;
    b.send(Message::WorkspaceLeave { req_id: 5 }).await;
    b.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
        .await;
    let pushed = catalog_push(&mut a, |s| s.iter().all(|s| s.id != second.id)).await;
    let abandoned = pushed.iter().find(|s| s.participant_count == 0).unwrap().id;
    a.send(Message::WorkspaceDeleteSpace {
        req_id: 2,
        space_id: abandoned,
    })
    .await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
        .await;
    catalog_push(&mut a, |s| s.iter().all(|s| s.id != abandoned)).await;
    let mut c = host.client().await;
    claim(&mut c, 1).await;
    catalog_push(&mut a, |s| {
        s.iter().map(|s| s.participant_count).sum::<u32>() == 2
    })
    .await;
    drop(c);
    catalog_push(&mut a, |s| {
        s.iter().map(|s| s.participant_count).sum::<u32>() == 1
    })
    .await;
    host.shutdown().await;
}

#[tokio::test]
async fn disconnect_releases_the_lease() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    claim(&mut b, 1).await;
    let held = spaces(&mut b, 2).await;
    assert_eq!(
        held.iter()
            .find(|s| s.id == space.id)
            .unwrap()
            .participant_count,
        1
    );
    drop(a);
    let deadline = Instant::now() + WAIT;
    loop {
        let now = spaces(&mut b, 3).await;
        if now
            .iter()
            .find(|s| s.id == space.id)
            .unwrap()
            .participant_count
            == 0
        {
            break;
        }
        assert!(Instant::now() < deadline, "lease never released");
        sleep(Duration::from_millis(20)).await;
    }
    let mut c = host.client().await;
    let (reclaimed, _) = claim(&mut c, 1).await;
    assert_eq!(reclaimed.id, space.id);
    host.shutdown().await;
}

#[tokio::test]
async fn apply_without_lease_is_rejected() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    apply(&mut b, 1, space.id, space.revision).await;
    expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
    claim(&mut b, 2).await;
    apply(&mut b, 3, space.id, space.revision).await;
    expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
    host.shutdown().await;
}

fn tab_with_one_leaf() -> StoredTab {
    let group = labonair_layout::snapshot::PaneGroupSnapshot {
        title: None,
        pinned: false,
        tree: labonair_layout::snapshot::SerializedTree {
            root: Some(labonair_layout::snapshot::SerializedNode::Pane {
                id: 1,
                pane: labonair_layout::snapshot::SerializedPane {
                    kind: "editor".into(),
                    state: serde_json::json!({"p": 1}),
                    label: None,
                },
            }),
            active: None,
        },
    };
    StoredTab {
        id: TabId::new(),
        payload: serde_json::to_value(group).unwrap(),
        scrollback_keys: Vec::new(),
    }
}

fn split_intent() -> labonair_layout::tree_intent::TreeIntent {
    labonair_layout::tree_intent::TreeIntent::SplitPane {
        pane: 1,
        direction: labonair_layout::pane_group::SplitDirection::Right,
        new_leaf: labonair_layout::snapshot::SerializedPane {
            kind: "editor".into(),
            state: serde_json::json!({"p": 2}),
            label: None,
        },
        balance: false,
    }
}

async fn add_tab_and_wait(client: &mut Client, space: &SpaceId, rev: u64, tab: StoredTab) {
    client
        .send(Message::WorkspaceApply {
            req_id: 10,
            space_id: *space,
            expected_revision: rev,
            change: WorkspaceChange::AddTab { tab, position: 0 },
        })
        .await;
    client
        .wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
}

#[tokio::test]
async fn tree_intent_is_applied_and_pushed() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    claim(&mut b, 1).await;
    b.send(Message::WorkspaceJoin {
        req_id: 2,
        space_id: space.id,
    })
    .await;
    b.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await;
    let tab = tab_with_one_leaf();
    let tab_id = tab.id;
    add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
    b.wait_msg(|m| matches!(m, Message::WorkspaceChanged { .. }))
        .await;

    a.send(Message::WorkspaceTreeIntent {
        req_id: 11,
        space_id: space.id,
        tab_id,
        expected_revision: space.revision + 1,
        intent: split_intent(),
    })
    .await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    let pushed = b
        .wait_msg(|m| {
            matches!(m, Message::WorkspaceChanged { batch, .. }
                if matches!(batch.changes.last().map(|c| &c.change), Some(WorkspaceChange::UpdateTab { .. })))
        })
        .await;
    let Message::WorkspaceChanged { batch, .. } = pushed else {
        unreachable!()
    };
    let Some(WorkspaceChange::UpdateTab { tab }) = batch.changes.last().map(|c| &c.change) else {
        unreachable!()
    };
    let group: labonair_layout::snapshot::PaneGroupSnapshot =
        serde_json::from_value(tab.payload.clone()).unwrap();
    assert_eq!(group.tree.leaf_count(), 2);
    host.shutdown().await;
}

#[tokio::test]
async fn tree_intent_keeps_the_scrollback_keys_of_the_tab_current() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    let tab = tab_with_one_leaf();
    let tab_id = tab.id;
    add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
    a.send(Message::WorkspaceTreeIntent {
        req_id: 11,
        space_id: space.id,
        tab_id,
        expected_revision: space.revision + 1,
        intent: labonair_layout::tree_intent::TreeIntent::SplitPane {
            pane: 1,
            direction: labonair_layout::pane_group::SplitDirection::Right,
            new_leaf: labonair_layout::snapshot::SerializedPane {
                kind: "terminal".into(),
                state: serde_json::json!({"kind": "local", "scrollbackId": "key-1"}),
                label: None,
            },
            balance: false,
        },
    })
    .await;
    a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    let pushed = a
        .wait_msg(|m| {
            matches!(m, Message::WorkspaceChanged { batch, .. }
                if matches!(batch.changes.last().map(|c| &c.change), Some(WorkspaceChange::UpdateTab { .. })))
        })
        .await;
    let Message::WorkspaceChanged { batch, .. } = pushed else {
        unreachable!()
    };
    let Some(WorkspaceChange::UpdateTab { tab }) = batch.changes.last().map(|c| &c.change) else {
        panic!("expected an UpdateTab")
    };
    assert_eq!(tab.scrollback_keys, vec!["key-1".to_string()]);
    host.shutdown().await;
}

#[tokio::test]
async fn tree_intent_stale_revision_conflicts() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    let tab = tab_with_one_leaf();
    let tab_id = tab.id;
    add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
    a.send(Message::WorkspaceTreeIntent {
        req_id: 11,
        space_id: space.id,
        tab_id,
        expected_revision: space.revision,
        intent: split_intent(),
    })
    .await;
    expect_error(&mut a, ErrorKind::WorkspaceConflict).await;
    host.shutdown().await;
}

#[tokio::test]
async fn tree_intent_without_lease_is_rejected() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let mut b = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    let tab = tab_with_one_leaf();
    let tab_id = tab.id;
    add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
    b.send(Message::WorkspaceTreeIntent {
        req_id: 1,
        space_id: space.id,
        tab_id,
        expected_revision: space.revision + 1,
        intent: split_intent(),
    })
    .await;
    expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
    host.shutdown().await;
}

#[tokio::test]
async fn invalid_tree_intent_is_rejected_and_last_close_removes_the_tab() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let (space, _) = claim(&mut a, 1).await;
    let tab = tab_with_one_leaf();
    let tab_id = tab.id;
    add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
    let rev = space.revision + 1;
    a.send(Message::WorkspaceTreeIntent {
        req_id: 11,
        space_id: space.id,
        tab_id,
        expected_revision: rev,
        intent: labonair_layout::tree_intent::TreeIntent::ClosePane {
            pane: 99,
            balance: false,
        },
    })
    .await;
    expect_error(&mut a, ErrorKind::Rejected).await;
    a.send(Message::WorkspaceTreeIntent {
        req_id: 12,
        space_id: space.id,
        tab_id,
        expected_revision: rev,
        intent: labonair_layout::tree_intent::TreeIntent::ClosePane {
            pane: 1,
            balance: false,
        },
    })
    .await;
    let applied = a
        .wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
        .await;
    assert!(matches!(
        applied,
        Message::WorkspaceApplied { committed, .. }
            if matches!(committed.change, WorkspaceChange::RemoveTab { .. })
    ));
    host.shutdown().await;
}
