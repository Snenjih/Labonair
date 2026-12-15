use super::*;

pub(super) fn handle(
    conn: &mut Conn,
    req_id: u64,
    source_space: SpaceId,
    expected_source_revision: u64,
    destination_space: SpaceId,
    tab_id: TabId,
    position: u32,
) {
    let lease = match conn.held_lease() {
        Some(lease) if lease.space_id == source_space => lease,
        _ => return conn.workspace_failed(req_id, &StoreError::LeaseLost),
    };
    let store = &conn.state.workspace;
    let moved = match store.move_tab_between_spaces(
        &lease,
        expected_source_revision,
        destination_space,
        tab_id,
        position,
        unix_now(),
    ) {
        Ok(moved) => moved,
        Err(error) => return conn.workspace_failed(req_id, &error),
    };
    let source_batch = match store.changes_since(source_space, expected_source_revision) {
        Ok(batch) => batch,
        Err(error) => return conn.workspace_failed(req_id, &error),
    };
    let destination_batch = match store.changes_since(destination_space, moved.1.revision - 1) {
        Ok(batch) => batch,
        Err(error) => return conn.workspace_failed(req_id, &error),
    };
    conn.outbox.push_control(&Message::WorkspaceMovedTab {
        req_id,
        source: moved.0,
        destination: moved.1,
    });
    for held in lock(&conn.state.workspace_leases).values() {
        let push = if held.lease.space_id == source_space {
            Some((source_space, &source_batch))
        } else if held.lease.space_id == destination_space {
            Some((destination_space, &destination_batch))
        } else {
            None
        };
        if let Some((space_id, batch)) = push {
            held.outbox.push_control(&Message::WorkspaceChanged {
                space_id,
                batch: batch.clone(),
            });
        }
    }
    conn.state.workspace_broadcast();
}
