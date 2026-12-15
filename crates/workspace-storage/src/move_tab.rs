// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Atomic movement of a stored tab between Spaces.

use super::*;

impl WorkspaceStorage {
    /// Move one tab between two Spaces as one transaction. The caller must
    /// hold the source lease; a destination participant receives its own
    /// change-log entry and push after commit.
    pub fn move_tab_between_spaces(
        &self,
        lease: &WorkspaceLease,
        expected_source_revision: u64,
        destination: SpaceId,
        tab_id: TabId,
        position: u32,
        now: i64,
    ) -> StoreResult<(CommittedChange, CommittedChange)> {
        if lease.space_id == destination {
            return Err(StoreError::Invalid(
                "the source and destination Spaces must differ".into(),
            ));
        }
        let mut connection = self.connection();
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        validate_lease(&tx, lease, now)?;
        let source = read_space(&tx, lease.space_id, now)?
            .ok_or(StoreError::SpaceNotFound(lease.space_id))?;
        let destination_space =
            read_space(&tx, destination, now)?.ok_or(StoreError::SpaceNotFound(destination))?;
        if source.revision != expected_source_revision {
            return Err(StoreError::StaleRevision {
                expected: expected_source_revision,
                current: source.revision,
            });
        }
        let tab = source
            .tabs
            .into_iter()
            .find(|tab| tab.id == tab_id)
            .ok_or(StoreError::TabNotFound(tab_id))?;
        let destination_pinned = destination_space
            .tabs
            .iter()
            .filter(|tab| tab.payload.get("pinned").and_then(Value::as_bool) == Some(true))
            .count() as u32;
        let requested_position = position.min(destination_space.tabs.len() as u32);
        let position = if tab.payload.get("pinned").and_then(Value::as_bool) == Some(true) {
            requested_position.min(destination_pinned)
        } else {
            requested_position.max(destination_pinned)
        };
        let source_change = WorkspaceChange::RemoveTab { tab_id };
        let destination_change = WorkspaceChange::AddTab { tab, position };
        apply_change_rows(&tx, lease.space_id, &source_change)?;
        apply_change_rows(&tx, destination, &destination_change)?;
        let source_revision = expected_source_revision
            .checked_add(1)
            .ok_or_else(|| StoreError::Invalid("Space revision exhausted".into()))?;
        let destination_revision = destination_space
            .revision
            .checked_add(1)
            .ok_or_else(|| StoreError::Invalid("Space revision exhausted".into()))?;
        for (space_id, revision, change) in [
            (lease.space_id, source_revision, &source_change),
            (destination, destination_revision, &destination_change),
        ] {
            tx.execute(
                "UPDATE spaces SET revision = ?1 WHERE space_id = ?2",
                params![revision as i64, space_id.to_string()],
            )?;
            tx.execute(
                "INSERT INTO changes(space_id, revision, change_json, committed_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    space_id.to_string(),
                    revision as i64,
                    serde_json::to_string(change)?,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok((
            CommittedChange {
                space_id: lease.space_id,
                revision: source_revision,
                change: source_change,
            },
            CommittedChange {
                space_id: destination,
                revision: destination_revision,
                change: destination_change,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const TTL: Duration = Duration::from_secs(30);

    fn tab(name: &str) -> StoredTab {
        StoredTab {
            id: TabId::new(),
            payload: serde_json::json!({"name": name, "pane": PaneId::new()}),
            scrollback_keys: Vec::new(),
        }
    }

    #[test]
    fn moving_a_tab_between_spaces_is_atomic_and_preserves_scrollback_refs() {
        let store = WorkspaceStorage::in_memory().unwrap();
        let (lease, source) = store
            .claim_startup(WorkspaceInstanceId::new(), NOW, TTL, true)
            .unwrap();
        let destination_id = SpaceId::new();
        store
            .create_space(&lease, destination_id, "Destination", &source.identity, NOW)
            .unwrap();
        let moved = StoredTab {
            scrollback_keys: vec!["scrollback-a".into()],
            ..tab("terminal")
        };
        store
            .apply_change(
                &lease,
                0,
                WorkspaceChange::AddTab {
                    tab: moved.clone(),
                    position: 0,
                },
                NOW,
            )
            .unwrap();

        let (source_change, destination_change) = store
            .move_tab_between_spaces(&lease, 1, destination_id, moved.id, 0, NOW)
            .unwrap();
        assert_eq!(
            source_change.change,
            WorkspaceChange::RemoveTab { tab_id: moved.id }
        );
        assert_eq!(
            destination_change.change,
            WorkspaceChange::AddTab {
                tab: moved.clone(),
                position: 0,
            }
        );
        assert!(store
            .load_space(source.id, NOW)
            .unwrap()
            .unwrap()
            .tabs
            .is_empty());
        assert_eq!(
            store.load_space(destination_id, NOW).unwrap().unwrap().tabs,
            [moved]
        );
        assert_eq!(
            store.referenced_scrollback_keys().unwrap(),
            ["scrollback-a"]
        );
        assert_eq!(store.changes_since(source.id, 1).unwrap().changes.len(), 1);
        assert_eq!(
            store
                .changes_since(destination_id, 0)
                .unwrap()
                .changes
                .len(),
            1
        );
    }

    #[test]
    fn cross_space_moves_keep_pinned_tabs_before_unpinned_tabs() {
        let store = WorkspaceStorage::in_memory().unwrap();
        let (lease, source) = store
            .claim_startup(WorkspaceInstanceId::new(), NOW, TTL, true)
            .unwrap();
        let destination_id = SpaceId::new();
        store
            .create_space(&lease, destination_id, "Destination", &source.identity, NOW)
            .unwrap();
        let (destination_lease, _) = store
            .join_space(WorkspaceInstanceId::new(), destination_id, NOW, TTL)
            .unwrap();
        let mut moved_unpinned = tab("unpinned");
        moved_unpinned.payload["pinned"] = Value::Bool(false);
        let mut moved_pinned = tab("pinned");
        moved_pinned.payload["pinned"] = Value::Bool(true);
        for (position, tab) in [moved_unpinned.clone(), moved_pinned.clone()]
            .into_iter()
            .enumerate()
        {
            store
                .apply_change(
                    &lease,
                    position as u64,
                    WorkspaceChange::AddTab { tab, position: 0 },
                    NOW,
                )
                .unwrap();
        }
        let mut destination_pinned = tab("destination pinned");
        destination_pinned.payload["pinned"] = Value::Bool(true);
        store
            .apply_change(
                &destination_lease,
                0,
                WorkspaceChange::AddTab {
                    tab: destination_pinned.clone(),
                    position: 0,
                },
                NOW,
            )
            .unwrap();

        let (_, unpinned_change) = store
            .move_tab_between_spaces(&lease, 2, destination_id, moved_unpinned.id, 0, NOW)
            .unwrap();
        assert!(matches!(
            unpinned_change.change,
            WorkspaceChange::AddTab { position: 1, .. }
        ));
        let (_, pinned_change) = store
            .move_tab_between_spaces(&lease, 3, destination_id, moved_pinned.id, 99, NOW)
            .unwrap();
        assert!(matches!(
            pinned_change.change,
            WorkspaceChange::AddTab { position: 1, .. }
        ));
        assert_eq!(
            store.load_space(destination_id, NOW).unwrap().unwrap().tabs,
            [destination_pinned, moved_pinned, moved_unpinned]
        );
    }
}
