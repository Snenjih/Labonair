// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! One client connection: handshake, request dispatch and the per-connection state.

use super::*;

pub(super) struct Conn {
    pub(super) id: u64,
    pub(super) state: Arc<State>,
    pub(super) outbox: Arc<Outbox>,
    pub(super) compatible: bool,
    pub(super) attached: HashSet<SessionId>,
}

impl Conn {
    pub(super) fn error(
        &self,
        kind: ErrorKind,
        req_id: Option<u64>,
        session: Option<SessionId>,
        message: impl Into<String>,
    ) {
        self.outbox.push_control(&Message::Error {
            req_id,
            session,
            kind,
            message: message.into(),
        });
    }

    pub(super) fn workspace_failed(&self, req_id: u64, error: &StoreError) {
        self.error(
            workspace_error(error),
            Some(req_id),
            None,
            error.to_string(),
        );
    }

    pub(super) fn held_lease(&self) -> Option<WorkspaceLease> {
        lock(&self.state.workspace_leases)
            .get(&self.id)
            .map(|held| held.lease.clone())
    }

    pub(super) fn workspace_claimed(
        &self,
        req_id: u64,
        restore: bool,
        lease: WorkspaceLease,
        space: labonair_workspace_storage::StoredSpace,
    ) {
        let generation = lease.generation;
        if self.state.snapshot_restore.swap(restore, Ordering::SeqCst) != restore {
            self.state.snapshot_dirty.notify_one();
        }
        lock(&self.state.workspace_leases).insert(
            self.id,
            HeldLease {
                lease,
                restore,
                outbox: Arc::clone(&self.outbox),
            },
        );
        self.outbox.push_control(&Message::WorkspaceClaimed {
            req_id,
            space,
            generation,
        });
        self.state.workspace_broadcast();
    }

    pub(super) fn workspace_claim(
        &mut self,
        req_id: u64,
        instance_id: WorkspaceInstanceId,
        restore: bool,
    ) {
        if self.held_lease().is_some() {
            return self.error(
                ErrorKind::Rejected,
                Some(req_id),
                None,
                "this connection already holds a workspace lease",
            );
        }
        match self.state.workspace.claim_startup(
            instance_id,
            unix_now(),
            WORKSPACE_LEASE_TTL,
            restore,
        ) {
            Ok((lease, space)) => self.workspace_claimed(req_id, restore, lease, space),
            Err(e) => self.workspace_failed(req_id, &e),
        }
    }

    /// Move the held lease to `target`, or to a new empty Space when `None`.
    pub(super) fn workspace_switch(&mut self, req_id: u64, target: Option<SpaceId>) {
        let Some(held) = lock(&self.state.workspace_leases)
            .get(&self.id)
            .map(|h| (h.lease.clone(), h.restore))
        else {
            return self.workspace_failed(req_id, &StoreError::LeaseLost);
        };
        let (lease, restore) = held;
        let now = unix_now();
        let store = &self.state.workspace;
        let result = (|| {
            let target = match target {
                Some(target) => target,
                None => {
                    let identity = store
                        .load_space(lease.space_id, now)?
                        .map_or(serde_json::Value::Null, |s| s.identity);
                    let number = store.list_spaces(now)?.len() + 1;
                    let id = SpaceId::new();
                    store.create_space(&lease, id, &format!("Space {number}"), &identity, now)?;
                    id
                }
            };
            store.switch_space(&lease, target, now, WORKSPACE_LEASE_TTL)
        })();
        match result {
            Ok((lease, space)) => self.workspace_claimed(req_id, restore, lease, space),
            Err(e) => self.workspace_failed(req_id, &e),
        }
    }

    pub(super) fn workspace_apply(
        &mut self,
        req_id: u64,
        space_id: SpaceId,
        expected_revision: u64,
        change: labonair_workspace_storage::WorkspaceChange,
    ) {
        let lease = match self.held_lease() {
            Some(lease) if lease.space_id == space_id => lease,
            _ => return self.workspace_failed(req_id, &StoreError::LeaseLost),
        };
        let store = &self.state.workspace;
        let result = store
            .apply_change(&lease, expected_revision, change, unix_now())
            .and_then(|_| store.changes_since(space_id, expected_revision));
        let batch = match result {
            Ok(batch) => batch,
            Err(e) => return self.workspace_failed(req_id, &e),
        };
        let Some(committed) = batch.changes.last().cloned() else {
            return self.error(
                ErrorKind::Rejected,
                Some(req_id),
                None,
                "committed change missing from the log",
            );
        };
        self.outbox
            .push_control(&Message::WorkspaceApplied { req_id, committed });
        let push = Message::WorkspaceChanged { space_id, batch };
        for held in lock(&self.state.workspace_leases).values() {
            if held.lease.space_id == space_id {
                held.outbox.push_control(&push);
            }
        }
        self.state.workspace_broadcast();
    }

    /// Apply a pane-tree intent to one stored tab and commit it through
    /// [`Self::workspace_apply`] (same lease, revision check and push).
    pub(super) fn workspace_tree_intent(
        &mut self,
        req_id: u64,
        space_id: SpaceId,
        tab_id: TabId,
        expected_revision: u64,
        intent: TreeIntent,
    ) {
        if self
            .held_lease()
            .is_none_or(|lease| lease.space_id != space_id)
        {
            return self.workspace_failed(req_id, &StoreError::LeaseLost);
        }
        let space = match self.state.workspace.load_space(space_id, unix_now()) {
            Ok(Some(space)) => space,
            Ok(None) => return self.workspace_failed(req_id, &StoreError::SpaceNotFound(space_id)),
            Err(e) => return self.workspace_failed(req_id, &e),
        };
        let Some(mut tab) = space.tabs.into_iter().find(|t| t.id == tab_id) else {
            return self.error(ErrorKind::Rejected, Some(req_id), None, "tab not found");
        };
        let group = match serde_json::from_value::<PaneGroupSnapshot>(tab.payload.clone()) {
            Ok(group) => group,
            Err(e) => {
                let message = format!("tab payload is not a pane tree: {e}");
                return self.error(ErrorKind::Rejected, Some(req_id), None, message);
            }
        };
        let change = match apply_intent(group, intent) {
            Ok(TreeOutcome::RemoveTab) => WorkspaceChange::RemoveTab { tab_id },
            Ok(TreeOutcome::Updated(group)) => match serde_json::to_value(&group) {
                Ok(payload) => {
                    tab.payload = payload;
                    tab.scrollback_keys = labonair_layout::snapshot::scrollback_keys(&group.tree);
                    WorkspaceChange::UpdateTab { tab }
                }
                Err(e) => {
                    return self.error(ErrorKind::Rejected, Some(req_id), None, e.to_string())
                }
            },
            Err(e) => return self.error(ErrorKind::Rejected, Some(req_id), None, e.to_string()),
        };
        self.workspace_apply(req_id, space_id, expected_revision, change);
    }

    pub(super) fn hello(&mut self, hello: Hello) {
        self.compatible = hello.revision == API_REVISION;
        lock(&self.state.clients).insert(self.id, hello.tied_to_app);
        // Only the first Hello sets the default; later connections must not
        // change what other clients' sessions get (ADR 0006).
        if let Some(lines) = hello.scrollback_lines {
            if !self
                .state
                .scrollback_default_set
                .swap(true, Ordering::SeqCst)
            {
                self.state
                    .scrollback_lines
                    .store(clamp_scrollback(lines), Ordering::SeqCst);
            }
        }
        self.outbox.push_control(&Message::HelloAck(HelloAck {
            revision: API_REVISION,
            build_id: self.state.cfg.build_id.clone(),
            pid: std::process::id(),
            compatible: self.compatible,
            session_count: lock(&self.state.sessions).len() as u32,
            terminal_notifications: true,
            started_at: self.state.started_at,
            helper_hash: self.state.cfg.helper_hash.clone(),
        }));
    }

    pub(super) fn handle(&mut self, frame: Frame) {
        let outcome = catch_unwind(AssertUnwindSafe(|| match frame {
            Frame::Control(message) => self.handle_message(message),
            Frame::Data {
                kind: DataKind::SequencedInput,
                session,
                data,
            } => {
                if !self.compatible {
                    return;
                }
                let Some((attachment_id, sequence, input)) = decode_sequenced_input(&data) else {
                    self.error(
                        ErrorKind::Rejected,
                        None,
                        Some(session),
                        "truncated sequenced input frame",
                    );
                    return;
                };
                let Some(s) = self.state.session(session) else {
                    self.outbox.push_control(&Message::InputRejected {
                        session,
                        attachment_id,
                        sequence,
                        reason: "no such session".into(),
                    });
                    return;
                };
                match s.send_sequenced_input(self.id, attachment_id, sequence, input.to_vec()) {
                    Ok(acknowledged) => self.outbox.push_control(&Message::InputAck {
                        session,
                        attachment_id,
                        sequence: acknowledged,
                    }),
                    Err(reason) => self.outbox.push_control(&Message::InputRejected {
                        session,
                        attachment_id,
                        sequence,
                        reason,
                    }),
                }
            }
            Frame::Data { .. } => {}
        }));
        if outcome.is_err() {
            tracing::error!("panic while handling a client frame");
            self.error(ErrorKind::Unknown, None, None, "internal error");
        }
    }

    pub(super) fn handle_message(&mut self, message: Message) {
        if !self.compatible
            && !matches!(
                message,
                Message::ListSessions { .. }
                    | Message::ListProgramResumeReports { .. }
                    | Message::ClearProgramResumeReport { .. }
                    | Message::Kill { .. }
                    | Message::Shutdown
                    | Message::ShutdownIfIdle
                    | Message::Ping
            )
        {
            self.error(
                ErrorKind::Rejected,
                None,
                None,
                "incompatible protocol version",
            );
            return;
        }
        match message {
            Message::CreateSession {
                req_id,
                id,
                options,
                colors,
            } => match self.state.create_session(id, options, colors, false) {
                Ok(session) => self
                    .outbox
                    .push_control(&Message::Created { req_id, session }),
                Err(message) => self.error(ErrorKind::Rejected, Some(req_id), id, message),
            },
            Message::Attach {
                session,
                cols,
                rows,
                attachment_id,
            } => match self.state.session(session) {
                None => self.error(ErrorKind::Gone, None, Some(session), "no such session"),
                Some(s) => match s.attach(self.id, &self.outbox, attachment_id, cols, rows) {
                    Ok(()) => {
                        self.attached.insert(session);
                        self.state.snapshot_dirty.notify_one();
                    }
                    Err(message) => self.error(ErrorKind::Rejected, None, Some(session), message),
                },
            },
            Message::Detach { session } => {
                if let Some(s) = self.state.session(session) {
                    s.detach(self.id);
                }
                self.attached.remove(&session);
            }
            Message::Resize {
                session,
                cols,
                rows,
            } => {
                if let Some(s) = self.state.session(session) {
                    match s.resize(self.id, cols, rows) {
                        Ok(()) => self.state.snapshot_dirty.notify_one(),
                        Err(message) => {
                            self.error(ErrorKind::Rejected, None, Some(session), message)
                        }
                    }
                }
            }
            Message::RequestResizeControl { session } => {
                if let Some(s) = self.state.session(session) {
                    if let Err(message) = s.request_resize_control(self.id) {
                        self.error(ErrorKind::Rejected, None, Some(session), message);
                    }
                }
            }
            Message::Kill { session } => match self.state.remove_session(session) {
                Some(s) => retire(s),
                None => self.error(ErrorKind::Gone, None, Some(session), "no such session"),
            },
            Message::Ack { session } => match self.state.session(session) {
                Some(s) if s.is_exited() => {
                    if let Some(s) = self.state.remove_session(session) {
                        retire(s);
                    }
                }
                Some(_) => self.error(
                    ErrorKind::Rejected,
                    None,
                    Some(session),
                    "session is still running",
                ),
                None => {}
            },
            Message::ListSessions { req_id } => {
                let mut sessions: Vec<_> = lock(&self.state.sessions).values().cloned().collect();
                // SSH connections no pane owns (SFTP browsers, agent-opened
                // tabs) are not terminals to offer for recovery; they are
                // listed by `RpcCall::ListSshSessions`.
                sessions.retain(|s| !matches!(s.source, Source::Ssh(_)) || s.pane_tag.is_some());
                sessions.sort_by_key(|s| s.id);
                self.outbox.push_control(&Message::Sessions {
                    req_id,
                    sessions: sessions.iter().map(|s| s.info()).collect(),
                });
            }
            Message::ListProgramResumeReports { req_id, session } => {
                let reports = match self.state.session(session) {
                    Some(session) if matches!(&session.source, Source::Local { .. }) => {
                        crate::resume_storage::load_pane(
                            &self.state.cfg.data_dir,
                            &session.persist_key,
                        )
                        .map(|stored| stored.into_iter().map(|record| record.report).collect())
                    }
                    Some(_) => Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "program resume reports are available only for local PTYs",
                    )),
                    None => Err(io::Error::new(io::ErrorKind::NotFound, "no such session")),
                };
                match reports {
                    Ok(reports) => self
                        .outbox
                        .push_control(&Message::ProgramResumeReports { req_id, reports }),
                    Err(error) => self.error(
                        ErrorKind::Rejected,
                        Some(req_id),
                        Some(session),
                        error.to_string(),
                    ),
                }
            }
            Message::ClearProgramResumeReport {
                req_id,
                session,
                owner_pid,
            } => {
                let result = match self.state.session(session) {
                    Some(session) if matches!(&session.source, Source::Local { .. }) => {
                        crate::resume_storage::remove_owner(
                            &self.state.cfg.data_dir,
                            &session.persist_key,
                            owner_pid,
                        )
                    }
                    Some(_) => Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "program resume reports are available only for local PTYs",
                    )),
                    None => Err(io::Error::new(io::ErrorKind::NotFound, "no such session")),
                };
                match result {
                    Ok(()) => self
                        .outbox
                        .push_control(&Message::ProgramResumeCleared { req_id }),
                    Err(error) => self.error(
                        ErrorKind::Rejected,
                        Some(req_id),
                        Some(session),
                        error.to_string(),
                    ),
                }
            }
            Message::Shutdown => {
                self.state.announce_stop.store(true, Ordering::SeqCst);
                ServerHandle {
                    state: Arc::clone(&self.state),
                }
                .stop(ExitReason::Shutdown);
            }
            Message::Ping => self.outbox.push_control(&Message::Pong),
            Message::ShutdownIfIdle if self.state.holds_nothing() => {
                self.state.announce_stop.store(true, Ordering::SeqCst);
                ServerHandle {
                    state: Arc::clone(&self.state),
                }
                .stop(ExitReason::Shutdown);
            }
            Message::Rpc { req_id, call } => {
                ssh_host::spawn_rpc(&self.state, self.id, &self.outbox, req_id, call)
            }
            Message::Hello(_) => self.error(ErrorKind::Rejected, None, None, "duplicate hello"),
            Message::WorkspaceClaim {
                req_id,
                instance_id,
                restore,
            } => self.workspace_claim(req_id, instance_id, restore),
            Message::WorkspaceJoin { req_id, space_id } => {
                self.workspace_switch(req_id, Some(space_id))
            }
            Message::WorkspaceCreateSpace { req_id } => self.workspace_switch(req_id, None),
            Message::WorkspaceListSpaces { req_id } => {
                match self.state.workspace.list_spaces(unix_now()) {
                    Ok(spaces) => self
                        .outbox
                        .push_control(&Message::WorkspaceSpaces { req_id, spaces }),
                    Err(e) => self.workspace_failed(req_id, &e),
                }
            }
            message @ Message::WorkspaceReorderSpace { .. } => self.reorder_space(message),
            Message::WorkspaceApply {
                req_id,
                space_id,
                expected_revision,
                change,
            } => self.workspace_apply(req_id, space_id, expected_revision, change),
            Message::WorkspaceMoveTab {
                req_id,
                source_space,
                expected_source_revision,
                destination_space,
                tab_id,
                position,
            } => workspace_move_tab::handle(
                self,
                req_id,
                source_space,
                expected_source_revision,
                destination_space,
                tab_id,
                position,
            ),
            Message::WorkspaceTreeIntent {
                req_id,
                space_id,
                tab_id,
                expected_revision,
                intent,
            } => self.workspace_tree_intent(req_id, space_id, tab_id, expected_revision, intent),
            Message::WorkspaceLeave { req_id } => {
                let Some(held) = lock(&self.state.workspace_leases).remove(&self.id) else {
                    return self.workspace_failed(req_id, &StoreError::LeaseLost);
                };
                match self
                    .state
                    .workspace
                    .leave_and_delete_if_empty(&held.lease, unix_now())
                {
                    Ok(outcome) => {
                        self.outbox
                            .push_control(&Message::WorkspaceLeft { req_id, outcome });
                        self.state.workspace_broadcast();
                    }
                    Err(e) => self.workspace_failed(req_id, &e),
                }
            }
            Message::WorkspaceReadSpace { req_id, space_id } => {
                match self.state.workspace.load_space(space_id, unix_now()) {
                    Ok(Some(space)) => self.outbox.push_control(&Message::WorkspaceClaimed {
                        req_id,
                        space,
                        generation: 0,
                    }),
                    Ok(None) => self.workspace_failed(req_id, &StoreError::SpaceNotFound(space_id)),
                    Err(e) => self.workspace_failed(req_id, &e),
                }
            }
            Message::WorkspaceDeleteSpace { req_id, space_id } => {
                let Some(lease) = self.held_lease() else {
                    return self.workspace_failed(req_id, &StoreError::LeaseLost);
                };
                let result = self
                    .state
                    .workspace
                    .delete_space(&lease, space_id, unix_now());
                match result {
                    Ok(()) => {
                        self.outbox.push_control(&Message::WorkspaceLeft {
                            req_id,
                            outcome: LeaveOutcome::Deleted,
                        });
                        self.state.workspace_broadcast();
                        lock(&self.state.workspace_leases)
                            .retain(|_, held| held.lease.space_id != space_id);
                    }
                    Err(e) => self.workspace_failed(req_id, &e),
                }
            }
            Message::WorkspaceScrollbackRefs { req_id, except } => {
                let store = &self.state.workspace;
                let keys = match except {
                    Some((space, tab)) => store.referenced_scrollback_keys_except(space, tab),
                    None => store.referenced_scrollback_keys(),
                };
                match keys {
                    Ok(keys) => self
                        .outbox
                        .push_control(&Message::WorkspaceScrollbackKeys { req_id, keys }),
                    Err(e) => self.workspace_failed(req_id, &e),
                }
            }
            // Daemon -> client messages and future variants: not ours to act on.
            _ => {}
        }
    }
}

pub(super) async fn serve_connection(state: Arc<State>, stream: UnixStream) {
    let our_uid = unsafe { libc::getuid() };
    match stream.peer_cred() {
        Ok(cred) if cred.uid() == our_uid => {}
        Ok(cred) => {
            tracing::warn!(?cred, "rejecting connection from a different user");
            return;
        }
        // The app's reachability probe connects and closes at once.
        Err(error) => {
            tracing::debug!(%error, "connection closed before its credentials could be read");
            return;
        }
    }
    let (mut read_half, write_half) = stream.into_split();
    let outbox = Outbox::new(state.cfg.queue_limit);
    let writer = tokio::spawn(writer_loop(
        write_half,
        Arc::clone(&outbox),
        Arc::clone(&state),
    ));
    let mut conn = Conn {
        id: state.next_conn.fetch_add(1, Ordering::SeqCst),
        state: Arc::clone(&state),
        outbox: Arc::clone(&outbox),
        compatible: false,
        attached: HashSet::new(),
    };
    let mut closing_rx = state.closing_tx.subscribe();

    let first = tokio::time::timeout(HELLO_TIMEOUT, read_frame(&mut read_half)).await;
    if let Ok(Ok(Some(Frame::Control(Message::Hello(hello))))) = first {
        conn.hello(hello);
        loop {
            tokio::select! {
                frame = read_frame(&mut read_half) => match frame {
                    Ok(Some(frame)) => conn.handle(frame),
                    Ok(None) => break,
                    Err(error) => {
                        tracing::debug!(%error, "closing connection");
                        break;
                    }
                },
                _ = wait_closing(&mut closing_rx) => break,
            }
        }
    } else {
        tracing::debug!("connection did not open with a valid hello");
    }

    for id in &conn.attached {
        if let Some(session) = state.session(*id) {
            session.detach(conn.id);
        }
    }
    if let Some(ssh) = &state.ssh {
        ssh.unsubscribe(conn.id);
    }
    state.workspace_release(conn.id);
    // The last client decides: only one that asked for `tiedToApp` ends the host.
    let ends_host = {
        let mut clients = lock(&state.clients);
        clients.remove(&conn.id) == Some(true) && clients.is_empty()
    };
    if ends_host {
        state.stop(ExitReason::AppClosed);
    }
    if state.announce_stop.load(Ordering::SeqCst) {
        outbox.push_control(&Message::Stopping);
    }
    outbox.close();
    let _ = writer.await;
}
