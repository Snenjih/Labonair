// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! A hosted terminal session: its byte source, attachments, persistence and lifecycle.

use super::*;
use crate::protocol::MAX_FRAME_LEN;

#[derive(Clone)]
pub(super) struct AttachmentTarget {
    pub(super) conn: u64,
    pub(super) id: TerminalAttachmentId,
    pub(super) outbox: Arc<Outbox>,
    pub(super) overflowed: bool,
    /// Per-session attach order; the lowest remaining one inherits resize control.
    pub(super) seq: u64,
}

#[derive(Default)]
pub(super) struct Attachments {
    pub(super) clients: HashMap<TerminalAttachmentId, AttachmentTarget>,
    /// Highest contiguous input frame accepted for each attachment. Retained
    /// after disconnect so reconnect retries can be deduplicated.
    pub(super) input_sequences: HashMap<TerminalAttachmentId, u64>,
    pub(super) resize_controller: Option<TerminalAttachmentId>,
    pub(super) next_seq: u64,
    /// Detached attachments whose input sequence is still retained, oldest
    /// first. Bounded by `MAX_RETAINED_SEQUENCES`.
    pub(super) retired: VecDeque<TerminalAttachmentId>,
}

/// ADR 0006 §4: an attachment id is stable across reconnects and the host
/// keeps its input sequence to dedupe retries, so a detached attachment's
/// entry must survive a socket drop. To stop the map growing for the session
/// lifetime, only this many detached entries are kept (oldest evicted).
pub(super) const MAX_RETAINED_SEQUENCES: usize = 32;

pub(super) enum Status {
    Running,
    Exited { code: Option<i32>, at: Instant },
}

/// Where a session's bytes come from. Everything else (shadow emulator
/// access, client queue, status) is shared.
pub(super) enum Source {
    Local {
        term: Mutex<TerminalSession>,
        input: std::sync::mpsc::Sender<Vec<u8>>,
    },
    Ssh(Box<SshSource>),
}

/// Commands for the task that owns the SSH PTY write side.
pub(super) enum SshCmd {
    Write(Vec<u8>),
    Resize(u16, u16),
}

/// A hosted SSH shell: the shadow emulator is fed by the transport's output
/// sink; input and resizes go through [`SshCmd`] to `SshPtyService`.
pub(super) struct SshSource {
    pub(super) emulator: Mutex<TerminalEmulator>,
    pub(super) events: Mutex<std::sync::mpsc::Receiver<TerminalEvent>>,
    pub(super) cmd: tokio::sync::mpsc::UnboundedSender<SshCmd>,
    pub(super) ssh_id: String,
    pub(super) host_id: String,
    pub(super) connection: Arc<dyn labonair_ssh::SshConnectionService>,
    /// Humanized reason once the connection is gone.
    pub(super) lost: Mutex<Option<String>>,
    pub(super) connected: AtomicBool,
}

/// How a local session was spawned, for the snapshot (ADR 0008).
pub(super) struct Launch {
    pub(super) shell: Option<String>,
    pub(super) args: Vec<String>,
    pub(super) blocks: bool,
}

pub(super) struct Session {
    pub(super) id: SessionId,
    pub(super) pane_tag: Option<String>,
    pub(super) label: Option<String>,
    pub(super) persist_key: String,
    /// `Some` for local sessions.
    pub(super) launch: Option<Launch>,
    /// Recreated from the snapshot after a host restart.
    pub(super) restored: bool,
    pub(super) scrollback_lines: usize,
    pub(super) source: Source,
    pub(super) attachments: Arc<Mutex<Attachments>>,
    pub(super) input_order: Mutex<()>,
    pub(super) status: Mutex<Status>,
    pub(super) killed: AtomicBool,
    pub(super) notify: Arc<Notify>,
}

/// Mirror raw output to the attached client's queue. Runs under the emulator
/// lock, on the thread that feeds the emulator: copy and queue, never wait.
pub(super) fn mirror_output(attachments: &Mutex<Attachments>, id: SessionId, bytes: &[u8]) {
    let mut attachments = lock(attachments);
    for target in attachments.clients.values_mut() {
        if target.overflowed {
            continue;
        }
        if !target.outbox.push_output(id, bytes) {
            target.overflowed = true;
        }
    }
}

/// Persist key of a session created without a pane tag. Wire ids restart at 1
/// with every daemon lifetime, so an id-derived key would let a new lifetime
/// overwrite an older session's persisted scrollback (ADR 0006).
pub(super) fn untagged_persist_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Session {
    pub(super) fn snapshot_opts(&self) -> SnapshotOptions {
        SnapshotOptions {
            max_scrollback_lines: self.scrollback_lines,
            max_snapshot_bytes: MAX_FRAME_LEN,
        }
    }

    pub(super) fn is_exited(&self) -> bool {
        matches!(*lock(&self.status), Status::Exited { .. })
    }

    pub(super) fn send_control(&self, message: &Message) {
        for target in lock(&self.attachments).clients.values() {
            target.outbox.push_control(message);
        }
    }

    /// Forward a program notification to the resize-lease holder only, so
    /// several views never raise it twice.
    pub(super) fn send_notification(&self, notification: TerminalNotification) {
        let attachments = lock(&self.attachments);
        if let Some(target) = attachments
            .resize_controller
            .and_then(|id| attachments.clients.get(&id))
        {
            target.outbox.push_control(&Message::TerminalNotification {
                session: self.id,
                title: notification.title,
                body: notification.body,
            });
        }
    }

    /// Resize the PTY and the shadow emulator, send the snapshot and start the
    /// live stream, all under the emulator lock.
    pub(super) fn attach(
        self: &Arc<Self>,
        conn: u64,
        outbox: &Arc<Outbox>,
        attachment_id: TerminalAttachmentId,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
        let admission = lock(&self.input_order);
        let requested_dims = limits::grid_dims(cols, rows)?;
        self.with_emulator(|emulator, resize_pty| {
            let (count, controller, acknowledged_input_sequence) = {
                let mut attachments = lock(&self.attachments);
                if attachments.resize_controller.is_none() {
                    attachments.resize_controller = Some(attachment_id);
                }
                if attachments.resize_controller == Some(attachment_id) {
                    emulator.resize(requested_dims);
                    resize_pty(requested_dims);
                }
                attachments.retired.retain(|id| *id != attachment_id);
                attachments.next_seq += 1;
                let seq = attachments.next_seq;
                attachments.clients.insert(
                    attachment_id,
                    AttachmentTarget {
                        conn,
                        id: attachment_id,
                        outbox: Arc::clone(outbox),
                        overflowed: false,
                        seq,
                    },
                );
                (
                    attachments.clients.len() as u32,
                    attachments.resize_controller,
                    attachments
                        .input_sequences
                        .get(&attachment_id)
                        .copied()
                        .unwrap_or(0),
                )
            };
            let actual_dims = emulator.dimensions();
            let snapshot = emulator.snapshot(&self.snapshot_opts());
            outbox.push_control(&Message::Attached {
                session: self.id,
                cols: u16::try_from(actual_dims.columns).unwrap_or(u16::MAX),
                rows: u16::try_from(actual_dims.screen_lines).unwrap_or(u16::MAX),
                attachment_id,
                attached_count: count,
                resize_controller: controller,
                acknowledged_input_sequence,
            });
            outbox.push_data(DataKind::Snapshot, self.id, &snapshot);
            if let Some(reason) = self.lost_reason() {
                outbox.push_control(&Message::ConnectionLost {
                    session: self.id,
                    reason,
                });
            } else if let Status::Exited { code, .. } = *lock(&self.status) {
                outbox.push_control(&Message::SessionExited {
                    session: self.id,
                    exit_code: code,
                });
            }
            let state = Message::AttachmentState {
                session: self.id,
                attached_count: count,
                resize_controller: controller,
            };
            for target in lock(&self.attachments).clients.values() {
                target.outbox.push_control(&state);
            }
        })?;
        drop(admission);
        if lock(&self.attachments).resize_controller == Some(attachment_id) && !self.is_exited() {
            let dims = self.with_emulator(|emulator, _| emulator.dimensions())?;
            self.wiggle(dims);
        }
        Ok(())
    }

    /// SIGWINCH safety net after a snapshot: shrink the PTY (not the
    /// emulator) by one row, then restore the real size a moment later.
    pub(super) fn wiggle(self: &Arc<Self>, dims: TermDimensions) {
        let (small, _) = resize_wiggle_sizes(dims);
        if self.resize_pty(small).is_err() {
            return;
        }
        let session = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(WIGGLE_PAUSE).await;
            // Re-read the size: a Resize may have arrived in the meantime.
            let _ = session.with_emulator(|emulator, resize_pty| {
                resize_pty(emulator.dimensions());
            });
        });
    }

    /// Writer-side recovery after an overflow: a fresh snapshot replaces the
    /// dropped live output and the live stream restarts atomically.
    pub(super) fn resync(&self, outbox: &Arc<Outbox>) {
        let _ = self.with_emulator(|emulator, _| {
            let mut attachments = lock(&self.attachments);
            let Some(target) = attachments
                .clients
                .values_mut()
                .find(|target| target.overflowed && Arc::ptr_eq(&target.outbox, outbox))
            else {
                return;
            };
            let snapshot = emulator.snapshot(&self.snapshot_opts());
            target
                .outbox
                .push_data(DataKind::Resync, self.id, &snapshot);
            target.overflowed = false;
        });
    }

    pub(super) fn detach(&self, conn: u64) {
        let _admission = lock(&self.input_order);
        let state = {
            let mut attachments = lock(&self.attachments);
            let original_count = attachments.clients.len();
            let Attachments {
                clients, retired, ..
            } = &mut *attachments;
            clients.retain(|id, target| {
                let keep = target.conn != conn;
                if !keep {
                    retired.push_back(*id);
                }
                keep
            });
            if original_count == attachments.clients.len() {
                return;
            }
            while attachments.retired.len() > MAX_RETAINED_SEQUENCES {
                if let Some(old) = attachments.retired.pop_front() {
                    attachments.input_sequences.remove(&old);
                }
            }
            if attachments
                .resize_controller
                .is_some_and(|id| !attachments.clients.contains_key(&id))
            {
                attachments.resize_controller = attachments
                    .clients
                    .values()
                    .min_by_key(|target| target.seq)
                    .map(|target| target.id);
            }
            Message::AttachmentState {
                session: self.id,
                attached_count: attachments.clients.len() as u32,
                resize_controller: attachments.resize_controller,
            }
        };
        for target in lock(&self.attachments).clients.values() {
            target.outbox.push_control(&state);
        }
    }

    pub(super) fn resize(&self, conn: u64, cols: u16, rows: u16) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        let attachments = lock(&self.attachments);
        let controls_resize = attachments.resize_controller.is_some_and(|id| {
            attachments
                .clients
                .get(&id)
                .is_some_and(|target| target.conn == conn)
        });
        drop(attachments);
        if !controls_resize {
            return Err("this view does not hold terminal resize control".into());
        }
        self.apply_resize(cols, rows)
    }

    pub(super) fn resize_external(&self, cols: u16, rows: u16) -> Result<(), String> {
        if !lock(&self.attachments).clients.is_empty() {
            return Err("attached terminal views own the shared resize control".into());
        }
        self.apply_resize(cols, rows)
    }

    pub(super) fn apply_resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let dims = limits::grid_dims(cols, rows)?;
        self.with_emulator(|emulator, resize_pty| {
            emulator.resize(dims);
            resize_pty(dims);
        })?;
        Ok(())
    }

    pub(super) fn request_resize_control(&self, conn: u64) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        let state = {
            let mut attachments = lock(&self.attachments);
            let id = attachments
                .clients
                .values()
                .find(|target| target.conn == conn)
                .map(|target| target.id)
                .ok_or_else(|| "client is not attached to this session".to_string())?;
            attachments.resize_controller = Some(id);
            Message::AttachmentState {
                session: self.id,
                attached_count: attachments.clients.len() as u32,
                resize_controller: attachments.resize_controller,
            }
        };
        for target in lock(&self.attachments).clients.values() {
            target.outbox.push_control(&state);
        }
        Ok(())
    }

    pub(super) fn send_external_input(&self, data: Vec<u8>) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        self.send_input(data)
    }

    pub(super) fn send_sequenced_input(
        &self,
        conn: u64,
        attachment_id: TerminalAttachmentId,
        sequence: u64,
        data: Vec<u8>,
    ) -> Result<u64, String> {
        let _admission = lock(&self.input_order);
        let mut attachments = lock(&self.attachments);
        if attachments
            .clients
            .get(&attachment_id)
            .is_none_or(|target| target.conn != conn)
        {
            return Err("client is not attached with this input identity".into());
        }
        let last = attachments
            .input_sequences
            .get(&attachment_id)
            .copied()
            .unwrap_or(0);
        if sequence <= last {
            return Ok(last);
        }
        let expected = last.saturating_add(1);
        if sequence != expected {
            return Err(format!("input sequence gap: expected {expected}"));
        }
        self.send_input(data)?;
        attachments.input_sequences.insert(attachment_id, sequence);
        Ok(sequence)
    }

    /// Run `f` under the shadow emulator's lock. `resize_pty` resizes the
    /// byte source (local PTY or SSH channel) without taking any other lock.
    pub(super) fn with_emulator<R>(
        &self,
        f: impl FnOnce(&mut TerminalEmulator, &dyn Fn(TermDimensions)) -> R,
    ) -> Result<R, String> {
        match &self.source {
            Source::Local { term, .. } => {
                let term = lock(term);
                term.with_emulator(|emulator| {
                    f(emulator, &|dims| {
                        let _ = term.resize_pty(dims);
                    })
                })
            }
            Source::Ssh(ssh) => {
                let mut emulator = ssh.emulator.lock().map_err(|_| "emulator poisoned")?;
                Ok(f(&mut emulator, &|dims| {
                    let _ = ssh.cmd.send(SshCmd::Resize(
                        dims.columns as u16,
                        dims.screen_lines as u16,
                    ));
                }))
            }
        }
    }

    /// Resize only the byte source (not the emulator).
    pub(super) fn resize_pty(&self, dims: TermDimensions) -> Result<(), String> {
        match &self.source {
            Source::Local { term, .. } => lock(term).resize_pty(dims),
            Source::Ssh(ssh) => ssh
                .cmd
                .send(SshCmd::Resize(
                    dims.columns as u16,
                    dims.screen_lines as u16,
                ))
                .map_err(|e| e.to_string()),
        }
    }

    /// Queue user input for the byte source.
    pub(super) fn send_input(&self, data: Vec<u8>) -> Result<(), String> {
        match &self.source {
            Source::Local { input, .. } => input.send(data).map_err(|error| error.to_string()),
            Source::Ssh(ssh) => ssh
                .cmd
                .send(SshCmd::Write(data))
                .map_err(|error| error.to_string()),
        }
    }

    /// Why the SSH connection behind this session is gone, if it is.
    pub(super) fn lost_reason(&self) -> Option<String> {
        match &self.source {
            Source::Ssh(ssh) => lock(&ssh.lost).clone(),
            Source::Local { .. } => None,
        }
    }

    /// SSH output arrived: parse it into the shadow emulator and mirror it to
    /// the attached client, exactly like the local PTY reader does.
    pub(super) fn feed_ssh(&self, bytes: &[u8]) {
        let Source::Ssh(ssh) = &self.source else {
            return;
        };
        let mut emulator = lock(&ssh.emulator);
        let mut events = emulator.feed(bytes);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            mirror_output(&self.attachments, self.id, bytes)
        }));
        // DA/DSR answers of the shadow emulator go back to the remote shell.
        let replies = emulator.take_pty_output();
        drop(emulator);
        if !replies.is_empty() {
            let _ = ssh.cmd.send(SshCmd::Write(replies));
        }
        // Drained right here: nothing else reads this channel, and a full one
        // would block the emulator (see `send_event`).
        events.extend(lock(&ssh.events).try_iter());
        for event in events {
            if let TerminalEvent::Notification(notification) = event {
                self.send_notification(notification);
            } else if let Some(event) = map_event(event) {
                self.send_control(&Message::Event {
                    session: self.id,
                    event,
                });
            }
        }
    }

    /// The SSH connection is gone: the session becomes `Exited`-like until a
    /// client acks it. Never reconnects.
    pub(super) fn mark_ssh_lost(&self, reason: String) {
        let Source::Ssh(ssh) = &self.source else {
            return;
        };
        {
            let mut lost = lock(&ssh.lost);
            if lost.is_some() {
                return;
            }
            *lost = Some(reason.clone());
        }
        ssh.connected.store(false, Ordering::SeqCst);
        *lock(&self.status) = Status::Exited {
            code: None,
            at: Instant::now(),
        };
        self.send_control(&Message::ConnectionLost {
            session: self.id,
            reason,
        });
    }

    pub(super) fn info(&self) -> SessionInfo {
        let (cols, rows, cwd, title) = self
            .with_emulator(|emulator, _| {
                let dims = emulator.dimensions();
                let meta = emulator.metadata();
                (
                    dims.columns as u16,
                    dims.screen_lines as u16,
                    meta.cwd.clone(),
                    meta.title.clone(),
                )
            })
            .unwrap_or((0, 0, None, None));
        let exited = self.is_exited();
        let foreground = match &self.source {
            Source::Local { term, .. } if !exited => {
                lock(term).foreground_process().map(|process| process.name)
            }
            _ => None,
        };
        let (status, exit_code) = match *lock(&self.status) {
            Status::Running => (SessionStatus::Running, None),
            Status::Exited { code, .. } => (SessionStatus::Exited, code),
        };
        let (attached_count, resize_controller) = {
            let attachments = lock(&self.attachments);
            (
                attachments.clients.len() as u32,
                attachments.resize_controller,
            )
        };
        SessionInfo {
            id: self.id,
            pane_tag: self.pane_tag.clone(),
            label: self.label.clone(),
            cwd,
            title,
            status,
            exit_code,
            attached: attached_count > 0,
            attached_count,
            resize_controller,
            cols,
            rows,
            foreground,
            persist_key: self.persist_key.clone(),
            restored: self.restored,
        }
    }

    /// The snapshot entry of a running local session that a pane can find
    /// again by its tag (ADR 0008).
    pub(super) fn snapshot_entry(&self) -> Option<session_snapshot::Entry> {
        let (launch, key) = (self.launch.as_ref()?, self.pane_tag.clone()?);
        if self.is_exited() {
            return None;
        }
        let (cols, rows, cwd) = self
            .with_emulator(|emulator, _| {
                let dims = emulator.dimensions();
                (
                    dims.columns as u16,
                    dims.screen_lines as u16,
                    emulator.metadata().cwd.clone(),
                )
            })
            .ok()?;
        let (shell, args) =
            session_snapshot::restorable_program(launch.shell.as_deref(), &launch.args);
        Some(session_snapshot::Entry {
            key,
            shell,
            args,
            cwd,
            cols,
            rows,
            label: self.label.clone(),
            blocks: launch.blocks,
            scrollback_lines: u32::try_from(self.scrollback_lines).unwrap_or(u32::MAX),
        })
    }

    /// Persist the scrollback so a reboot/logout falls back to replay.
    pub(super) fn persist_scrollback(&self, data_dir: &Path) {
        let ansi = self
            .with_emulator(|emulator, _| emulator.serialize_scrollback(Some(self.scrollback_lines)))
            .unwrap_or_default();
        if let Err(error) = scrollback::save(data_dir, &self.persist_key, &ansi, None) {
            tracing::warn!(session = self.id, %error, "persisting scrollback failed");
        }
    }
}

/// Drop a session off the async threads: `TerminalSession::drop` kills the
/// child and joins the reader.
pub(super) fn retire(session: Arc<Session>) {
    session.killed.store(true, Ordering::SeqCst);
    session.notify.notify_one();
    if let Source::Ssh(ssh) = &session.source {
        // Closing the connection ends the remote shell; the session and its
        // emulator are dropped with the last reference.
        let connection = Arc::clone(&ssh.connection);
        let ssh_id = labonair_ssh::SshSessionId::new(ssh.ssh_id.clone());
        tokio::spawn(async move {
            let _ = connection.disconnect(ssh_id).await;
        });
        return;
    }
    tokio::task::spawn_blocking(move || {
        let Source::Local { term, .. } = &session.source else {
            return;
        };
        let pid = {
            let term = lock(term);
            term.terminate(); // SIGHUP, like closing a terminal window
            term.shell_pid()
        };
        // Grace period for the shell to hang up, then SIGKILL its group.
        let mut gone = false;
        for _ in 0..40 {
            if lock(term).try_exit_code().is_some() {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let (false, Some(pid)) = (gone, pid) {
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }
        drop(session);
    });
}

pub(super) fn map_event(event: TerminalEvent) -> Option<SessionEvent> {
    Some(match event {
        TerminalEvent::Title(title) => SessionEvent::Title { title: Some(title) },
        TerminalEvent::ResetTitle => SessionEvent::Title { title: None },
        TerminalEvent::Cwd(cwd) => SessionEvent::Cwd { cwd },
        TerminalEvent::PromptStart => SessionEvent::PromptStart,
        TerminalEvent::PromptEnd => SessionEvent::PromptEnd,
        TerminalEvent::CommandStart(command) => SessionEvent::CommandStart { command },
        TerminalEvent::CommandFinished(exit_code) => SessionEvent::CommandFinished { exit_code },
        TerminalEvent::Bell => SessionEvent::Bell,
        _ => return None,
    })
}

/// Max wait for the exit status after PTY EOF: 200 polls x 25 ms = 5 s.
pub(super) const EXIT_STATUS_POLLS: u32 = 200;

/// Per-session task: drains the emulator's event channel (the reader blocks on
/// a full channel) and turns the end of the PTY into `Exited`.
pub(super) async fn session_task(state: Arc<State>, session: Arc<Session>) {
    let Source::Local { term, .. } = &session.source else {
        return;
    };
    loop {
        session.notify.notified().await;
        if session.killed.load(Ordering::SeqCst) {
            return;
        }
        let events = lock(term).drain_events();
        let mut exited = false;
        for event in events {
            if matches!(event, TerminalEvent::Exit | TerminalEvent::ChildExit(_)) {
                exited = true;
            } else if let TerminalEvent::Notification(notification) = event {
                session.send_notification(notification);
            } else if let TerminalEvent::ProgramResume(report) = event {
                let result = if report.clear {
                    crate::resume_storage::remove_owner(
                        &state.cfg.data_dir,
                        &session.persist_key,
                        report.pid,
                    )
                } else {
                    crate::resume_storage::save(&state.cfg.data_dir, &session.persist_key, &report)
                };
                if let Err(error) = result {
                    tracing::warn!(session = session.id, %error, "saving program resume report failed");
                }
                session.send_control(&Message::ProgramResumeUpdate {
                    session: session.id,
                    result: crate::protocol::ProgramResumeResult::Accepted { report },
                });
            } else if let TerminalEvent::ProgramResumeRejected { owner_pid } = event {
                if let Some(pid) = owner_pid {
                    if let Err(error) = crate::resume_storage::remove_owner(
                        &state.cfg.data_dir,
                        &session.persist_key,
                        pid,
                    ) {
                        tracing::warn!(session = session.id, %error, "removing rejected program resume report failed");
                    }
                }
                session.send_control(&Message::ProgramResumeUpdate {
                    session: session.id,
                    result: crate::protocol::ProgramResumeResult::Rejected { owner_pid },
                });
            } else if let Some(event) = map_event(event) {
                if matches!(event, SessionEvent::Cwd { .. }) {
                    state.snapshot_dirty.notify_one();
                }
                session.send_control(&Message::Event {
                    session: session.id,
                    event,
                });
            }
        }
        if !exited {
            continue;
        }
        // EOF can arrive a moment before the child is reapable; wait (async,
        // the runtime is never blocked) for the real status before giving up.
        let mut code = None;
        for _ in 0..EXIT_STATUS_POLLS {
            code = lock(term).try_exit_code();
            if code.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        *lock(&session.status) = Status::Exited {
            code,
            at: Instant::now(),
        };
        session.send_control(&Message::SessionExited {
            session: session.id,
            exit_code: code,
        });
        state.changed.notify_one();
        state.snapshot_dirty.notify_one();
        return;
    }
}

/// Coalesce queued input and write it on a dedicated thread, so a child that
/// stops reading can only stall its own session.
pub(super) fn spawn_input_thread(
    writer: Arc<Mutex<Box<dyn std::io::Write + Send>>>,
) -> std::io::Result<std::sync::mpsc::Sender<Vec<u8>>> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::Builder::new()
        .name("labonair-host-input".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            while let Ok(mut bytes) = rx.recv() {
                while let Ok(more) = rx.try_recv() {
                    bytes.extend_from_slice(&more);
                }
                let mut writer = lock(&writer);
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    return;
                }
            }
        })?;
    Ok(tx)
}
