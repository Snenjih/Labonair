// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Bounded per-client frame queue and its writer task.

use super::*;

pub(super) struct QFrame {
    pub(super) session: SessionId,
    /// Counts against the limit and is dropped on overflow.
    pub(super) output: bool,
    pub(super) bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct OutInner {
    pub(super) frames: VecDeque<QFrame>,
    pub(super) output_bytes: usize,
    pub(super) resync: Vec<SessionId>,
    /// When the oldest pending resync was queued.
    pub(super) resync_since: Option<Instant>,
    pub(super) closed: bool,
}

/// A pending resync is handed out after at most this long even if the queue
/// never empties (another session keeps streaming). It only replaces the
/// dropped output of its own session, so it cannot reorder other sessions.
pub(super) const RESYNC_MAX_DELAY: Duration = Duration::from_millis(200);

pub(super) enum Taken {
    Frames(Vec<QFrame>),
    Resync(Vec<SessionId>),
    Closed,
    Empty,
}

/// Frames waiting for one client. Producers never block: control and snapshot
/// frames are always queued, live output is bounded by `limit`.
pub(super) struct Outbox {
    pub(super) inner: Mutex<OutInner>,
    pub(super) notify: Notify,
    pub(super) limit: usize,
}

impl Outbox {
    pub(super) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(OutInner::default()),
            notify: Notify::new(),
            limit,
        })
    }

    pub(super) fn push_control(&self, message: &Message) {
        let Ok(bytes) = control_frame(message) else {
            return;
        };
        self.push(QFrame {
            session: 0,
            output: false,
            bytes,
        });
    }

    /// Queue a snapshot/resync frame unconditionally.
    pub(super) fn push_data(&self, kind: DataKind, session: SessionId, data: &[u8]) {
        self.push(QFrame {
            session,
            output: false,
            bytes: data_frame(kind, session, data),
        });
    }

    pub(super) fn push(&self, frame: QFrame) {
        let mut inner = lock(&self.inner);
        if inner.closed {
            return;
        }
        inner.frames.push_back(frame);
        drop(inner);
        self.notify.notify_one();
    }

    /// Queue live output. Returns `false` when the queue is full: the queued
    /// output of `session` has then been discarded and a resync is pending.
    pub(super) fn push_output(&self, session: SessionId, bytes: &[u8]) -> bool {
        let mut inner = lock(&self.inner);
        if inner.closed {
            return true;
        }
        if inner.output_bytes + bytes.len() > self.limit {
            let mut dropped = 0;
            inner.frames.retain(|frame| {
                let drop_it = frame.output && frame.session == session;
                if drop_it {
                    dropped += frame.bytes.len();
                }
                !drop_it
            });
            inner.output_bytes -= dropped.min(inner.output_bytes);
            if !inner.resync.contains(&session) {
                inner.resync.push(session);
            }
            inner.resync_since.get_or_insert_with(Instant::now);
            drop(inner);
            self.notify.notify_one();
            return false;
        }
        inner.output_bytes += bytes.len();
        inner.frames.push_back(QFrame {
            session,
            output: true,
            bytes: data_frame(DataKind::Output, session, bytes),
        });
        drop(inner);
        self.notify.notify_one();
        true
    }

    /// Next unit of work for the writer. Resyncs are handed out once the
    /// queue is empty (the client has caught up) or after `RESYNC_MAX_DELAY`.
    pub(super) fn take(&self) -> Taken {
        let mut inner = lock(&self.inner);
        let overdue = inner
            .resync_since
            .is_some_and(|since| since.elapsed() >= RESYNC_MAX_DELAY);
        if !inner.frames.is_empty() && !overdue {
            inner.output_bytes = 0;
            return Taken::Frames(inner.frames.drain(..).collect());
        }
        if !inner.resync.is_empty() {
            inner.resync_since = None;
            return Taken::Resync(std::mem::take(&mut inner.resync));
        }
        if inner.closed {
            Taken::Closed
        } else {
            Taken::Empty
        }
    }

    /// Stop accepting frames; the writer flushes what is queued, then ends.
    pub(super) fn close(&self) {
        lock(&self.inner).closed = true;
        self.notify.notify_one();
    }
}

pub(super) async fn writer_loop(
    write_half: OwnedWriteHalf,
    outbox: Arc<Outbox>,
    state: Arc<State>,
) {
    let mut writer = BufWriter::with_capacity(64 * 1024, write_half);
    loop {
        match outbox.take() {
            Taken::Frames(frames) => {
                for frame in frames {
                    if writer.write_all(&frame.bytes).await.is_err() {
                        outbox.close();
                        return;
                    }
                }
                if writer.flush().await.is_err() {
                    outbox.close();
                    return;
                }
            }
            Taken::Resync(sessions) => {
                for id in sessions {
                    if let Some(session) = state.session(id) {
                        session.resync(&outbox);
                    }
                }
            }
            Taken::Closed => {
                let _ = writer.shutdown().await;
                return;
            }
            Taken::Empty => outbox.notify.notified().await,
        }
    }
}
