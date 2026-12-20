use super::{unix_now, Conn, Message, StoreError};

impl Conn {
    pub(super) fn reorder_space(&mut self, message: Message) {
        let Message::WorkspaceReorderSpace {
            req_id,
            space_id,
            position,
        } = message
        else {
            return;
        };
        let Some(lease) = self.held_lease() else {
            return self.workspace_failed(req_id, &StoreError::LeaseLost);
        };
        match self
            .state
            .workspace
            .reorder_space(&lease, space_id, position as usize, unix_now())
        {
            Ok(()) => match self.state.workspace.list_spaces(unix_now()) {
                Ok(spaces) => {
                    self.state.workspace_broadcast();
                    self.outbox
                        .push_control(&Message::WorkspaceSpaces { req_id, spaces });
                }
                Err(error) => self.workspace_failed(req_id, &error),
            },
            Err(error) => self.workspace_failed(req_id, &error),
        }
    }
}
