// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Concrete SFTP transfer execution and capability adapters.

pub mod adapter;

use labonair_events::EventBus;
use labonair_ssh_transport::exec::exec_collect;
use labonair_ssh_transport::net_error::is_network_error;
use labonair_ssh_transport::remote_files::{
    discard, part_path, promote, resolve_link, Existing, RemoteFiles,
};
use labonair_ssh_transport::{RushSession, SshState};
use labonair_transfers::{
    ConflictMap, TransferDirection, TransferJob, TransferResolution, TransferSettings,
    TransferStatus, TransferStepPayload, WorkerMessage,
};
use labonair_util::time::now_millis;
use std::io::Read;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn compute_local_md5(path: &std::path::Path, chunk_size: usize) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut ctx = md5::Context::new();
    let mut buf = vec![0u8; chunk_size];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        ctx.consume(&buf[..n]);
    }
    Ok(format!("{:x}", ctx.finalize()))
}

/// Runs the (blocking, local-disk-only) MD5 hash on a dedicated blocking
/// thread — `compute_local_md5` itself stays untouched sync code, this just
/// gives it an async-friendly calling convention now that the rest of the
/// worker is async (per project rule: no blocking I/O on an async task).
async fn compute_local_md5_async(
    path: std::path::PathBuf,
    chunk_size: usize,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || compute_local_md5(&path, chunk_size))
        .await
        .map_err(|e| e.to_string())?
}

/// `None` when the remote has no usable `md5sum`; the transfer then relies on
/// its size check alone.
async fn compute_remote_md5(session: &RushSession, remote_path: &str) -> Option<String> {
    let command = format!("md5sum -- {}", labonair_util::shell::quote(remote_path));
    let out = exec_collect(session, command, None).await.ok()?;
    if out.exit_code != 0 {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
}
const PROGRESS_EMIT_INTERVAL_MS: u128 = 100;

fn expand_home(path: &str) -> String {
    labonair_filesystem::paths::expand_home(path)
        .map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

/// One finished job's outcome: id (for `cancel_tokens` bookkeeping), the job
/// itself (mutated in place by `process_job`, carried back out since it was
/// moved into the spawned task), its result, and the cancellation token that
/// was raced against during the transfer (checked here to tell a real
/// failure apart from a user-initiated cancel).
type JoinedJob = (String, TransferJob, Result<(), String>, CancellationToken);

pub async fn run_worker(
    mut rx: mpsc::Receiver<WorkerMessage>,
    ssh_state: SshState,
    events: EventBus,
    conflicts: ConflictMap,
    settings: Arc<TransferSettings>,
) {
    let mut queue: std::collections::VecDeque<TransferJob> = std::collections::VecDeque::new();
    // Per-job cancellation, replacing the old plain `HashSet<String>` that was
    // only checked once per CHUNK_SIZE iteration. A `CancellationToken` lets an
    // in-flight, genuinely-stalled chunk read/write be abandoned immediately
    // via `tokio::select!` instead of only being noticed in the gap between
    // chunks.
    let mut cancel_tokens: std::collections::HashMap<String, CancellationToken> =
        std::collections::HashMap::new();
    // Snapshot of each currently-running job (session_id/src/dest/direction),
    // keyed by job id — lets `SessionReconnected` find which in-flight jobs
    // belong to a given session without having to reach into `in_flight`
    // (whose `TransferJob`s are moved into their spawned tasks and only come
    // back out via `join_next()`). Populated right before spawn, removed in
    // `finish_job`.
    let mut running_snapshots: std::collections::HashMap<String, TransferJob> =
        std::collections::HashMap::new();
    // Job ids cancelled specifically because their session was reconnected
    // (as opposed to a genuine user-initiated cancel) — `finish_job` consults
    // this to know whether to re-enqueue a fresh equivalent job once the
    // cancelled one actually finishes.
    let mut reconnect_requeue: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Jobs currently running as their own spawned tasks, up to
    // `settings.max_concurrent` at a time. Bounding this via `JoinSet` (rather
    // than awaiting `process_job` inline like before) is what actually enables
    // concurrent transfers — the SFTP layer itself already supports concurrent
    // operations on one session (russh-sftp multiplexes requests by id over a
    // single background I/O task), so no session-level locking is needed here.
    let mut in_flight: tokio::task::JoinSet<JoinedJob> = tokio::task::JoinSet::new();

    loop {
        // Drain pending messages without blocking
        loop {
            match rx.try_recv() {
                Ok(WorkerMessage::Enqueue(job)) => {
                    cancel_tokens.entry(job.id.clone()).or_default();
                    emit_progress(&events, &job);
                    queue.push_back(job);
                }
                Ok(WorkerMessage::Cancel(id)) => {
                    cancel_tokens.entry(id.clone()).or_default().cancel();
                    queue.retain(|j| j.id != id);
                }
                Ok(WorkerMessage::ResolveConflict { job_id, resolution }) => {
                    let mut map = conflicts.lock().await;
                    if let Some(tx) = map.remove(&job_id) {
                        let _ = tx.send(resolution);
                    }
                }
                Ok(WorkerMessage::SessionReconnected(session_id)) => {
                    handle_session_reconnected(
                        &session_id,
                        &running_snapshots,
                        &cancel_tokens,
                        &mut reconnect_requeue,
                    );
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return,
            }
        }

        // Top up in-flight jobs to the currently configured concurrency cap.
        // Non-preemptive by design: lowering the cap mid-session doesn't
        // cancel already-running jobs, it only throttles new ones once
        // `in_flight` naturally drops below the new limit.
        let cap = settings
            .max_concurrent
            .load(std::sync::atomic::Ordering::Relaxed)
            .max(1);
        while in_flight.len() < cap {
            let Some(mut job) = queue.pop_front() else {
                break;
            };
            let token = cancel_tokens.entry(job.id.clone()).or_default().clone();
            if token.is_cancelled() {
                cancel_tokens.remove(&job.id);
                continue;
            }
            job.status = TransferStatus::Running;
            emit_progress(&events, &job);

            running_snapshots.insert(job.id.clone(), job.clone());
            let job_id = job.id.clone();
            let ssh_state_c = ssh_state.clone();
            let events_c = events.clone();
            let conflicts_c = conflicts.clone();
            let settings_c = settings.clone();
            let token_c = token.clone();
            in_flight.spawn(async move {
                let result = process_job(
                    &mut job,
                    &ssh_state_c,
                    &events_c,
                    &conflicts_c,
                    &token_c,
                    &settings_c,
                )
                .await;
                (job_id, job, result, token_c)
            });
        }

        if in_flight.is_empty() {
            // Nothing running (and therefore, since we always top up above,
            // the queue is empty too) — block until the next control message.
            match rx.recv().await {
                Some(WorkerMessage::Enqueue(job)) => {
                    cancel_tokens.entry(job.id.clone()).or_default();
                    emit_progress(&events, &job);
                    queue.push_back(job);
                }
                Some(WorkerMessage::Cancel(id)) => {
                    cancel_tokens.entry(id).or_default().cancel();
                }
                Some(WorkerMessage::ResolveConflict { job_id, resolution }) => {
                    let mut map = conflicts.lock().await;
                    if let Some(tx) = map.remove(&job_id) {
                        let _ = tx.send(resolution);
                    }
                }
                Some(WorkerMessage::SessionReconnected(session_id)) => {
                    // Nothing can be running while `in_flight` is empty (we
                    // only reach this branch then), so this is always a no-op
                    // here — kept for exhaustiveness, not because it does
                    // anything in this branch.
                    handle_session_reconnected(
                        &session_id,
                        &running_snapshots,
                        &cancel_tokens,
                        &mut reconnect_requeue,
                    );
                }
                None => return,
            }
            continue;
        }

        tokio::select! {
            msg = rx.recv() => match msg {
                Some(WorkerMessage::Enqueue(job)) => {
                    cancel_tokens.entry(job.id.clone()).or_default();
                    emit_progress(&events, &job);
                    queue.push_back(job);
                }
                Some(WorkerMessage::Cancel(id)) => {
                    cancel_tokens.entry(id.clone()).or_default().cancel();
                    queue.retain(|j| j.id != id);
                }
                Some(WorkerMessage::ResolveConflict { job_id, resolution }) => {
                    let mut map = conflicts.lock().await;
                    if let Some(tx) = map.remove(&job_id) {
                        let _ = tx.send(resolution);
                    }
                }
                Some(WorkerMessage::SessionReconnected(session_id)) => {
                    handle_session_reconnected(&session_id, &running_snapshots, &cancel_tokens, &mut reconnect_requeue);
                }
                None => {
                    while let Some(joined) = in_flight.join_next().await {
                        finish_job(joined, &events, &ssh_state, &mut cancel_tokens, &mut running_snapshots, &mut reconnect_requeue, &mut queue);
                    }
                    return;
                }
            },
            Some(joined) = in_flight.join_next() => {
                finish_job(joined, &events, &ssh_state, &mut cancel_tokens, &mut running_snapshots, &mut reconnect_requeue, &mut queue);
            }
        }
    }
}

/// Cancels every currently-running job belonging to `session_id` (e.g. after
/// a dual-pane SFTP tab reconnects) and marks them in `reconnect_requeue` so
/// `finish_job` re-enqueues a fresh equivalent job once each one actually
/// finishes. No-op (and therefore safe to call repeatedly, including twice in
/// quick succession) if nothing is currently running for that session.
fn handle_session_reconnected(
    session_id: &str,
    running_snapshots: &std::collections::HashMap<String, TransferJob>,
    cancel_tokens: &std::collections::HashMap<String, CancellationToken>,
    reconnect_requeue: &mut std::collections::HashSet<String>,
) {
    for (job_id, snapshot) in running_snapshots {
        if snapshot.session_id != session_id {
            continue;
        }
        if let Some(token) = cancel_tokens.get(job_id) {
            reconnect_requeue.insert(job_id.clone());
            token.cancel();
        }
    }
}

fn finish_job(
    joined: Result<JoinedJob, tokio::task::JoinError>,
    events: &EventBus,
    ssh_state: &SshState,
    cancel_tokens: &mut std::collections::HashMap<String, CancellationToken>,
    running_snapshots: &mut std::collections::HashMap<String, TransferJob>,
    reconnect_requeue: &mut std::collections::HashSet<String>,
    queue: &mut std::collections::VecDeque<TransferJob>,
) {
    match joined {
        Ok((job_id, mut job, result, token)) => {
            cancel_tokens.remove(&job_id);
            running_snapshots.remove(&job_id);
            let requeue_for_reconnect = reconnect_requeue.remove(&job_id);
            match result {
                Ok(()) => {
                    job.status = TransferStatus::Completed;
                    emit_progress(events, &job);
                }
                Err(e) => {
                    // Detect network-level failures and report them so the UI
                    // can show the reconnect overlay (same event as pty.rs).
                    let was_cancelled = token.is_cancelled();
                    if !was_cancelled && is_network_error(&e) {
                        if let Ok(mut map) = ssh_state.0.lock() {
                            map.remove(&job.session_id);
                        }
                        let _ = events.emit(
                            "ssh_connection_lost",
                            serde_json::json!({
                                "session_id": job.session_id,
                                "reason": e,
                            }),
                        );
                    }
                    job.status = if was_cancelled {
                        TransferStatus::Cancelled
                    } else {
                        TransferStatus::Failed(e)
                    };
                    emit_progress(events, &job);
                }
            }
            if requeue_for_reconnect {
                let fresh = TransferJob {
                    id: uuid::Uuid::new_v4().to_string(),
                    session_id: job.session_id.clone(),
                    host_id: job.host_id.clone(),
                    src_path: job.src_path.clone(),
                    dest_path: job.dest_path.clone(),
                    direction: job.direction,
                    status: TransferStatus::Queued,
                    bytes_total: 0,
                    bytes_transferred: 0,
                    speed_bps: 0.0,
                    skipped_count: 0,
                };
                cancel_tokens.entry(fresh.id.clone()).or_default();
                emit_progress(events, &fresh);
                queue.push_back(fresh);
            }
        }
        Err(join_err) => {
            // The task panicked — the `TransferJob` was moved into it and is
            // lost along with it, so there's no per-job UI state to reconcile
            // here. Every realistic SFTP failure mode already returns a
            // `Result` through the path above; a panic indicates a bug worth
            // surfacing loudly rather than a transfer outcome to handle.
            tracing::error!("[sftp] worker task panicked: {join_err}");
        }
    }
}

fn emit_progress(events: &EventBus, job: &TransferJob) {
    let _ = events.emit("transfer_progress", job);
}

/// Emits a timestamped step for a transfer's per-job log (shown in the transfer
/// manager popup).
fn emit_step(events: &EventBus, job_id: &str, message: impl Into<String>) {
    let _ = events.emit(
        "transfer_step",
        TransferStepPayload {
            job_id: job_id.to_string(),
            ts: now_millis(),
            message: message.into(),
        },
    );
}

/// Everything a running job needs besides the job and the connection.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    events: &'a EventBus,
    conflicts: &'a ConflictMap,
    cancel: &'a CancellationToken,
    settings: &'a TransferSettings,
}

impl Ctx<'_> {
    fn chunk_size(&self) -> usize {
        self.settings
            .chunk_size
            .load(std::sync::atomic::Ordering::Relaxed)
            .max(4096)
    }

    fn check_cancelled(&self) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            return Err("cancelled".to_string());
        }
        Ok(())
    }
}

async fn process_job(
    job: &mut TransferJob,
    ssh_state: &SshState,
    events: &EventBus,
    conflicts: &ConflictMap,
    cancel_token: &CancellationToken,
    settings: &TransferSettings,
) -> Result<(), String> {
    tracing::info!(
        "[sftp] starting {:?} | id={} tab={} src={} dest={}",
        job.direction,
        job.id,
        job.session_id,
        job.src_path,
        job.dest_path
    );
    emit_step(
        events,
        &job.id,
        format!("Transfer started: {} → {}", job.src_path, job.dest_path),
    );
    let ctx = Ctx {
        events,
        conflicts,
        cancel: cancel_token,
        settings,
    };
    let result = match get_session_and_sftp(ssh_state, &job.session_id) {
        Ok((session, sftp)) => {
            emit_step(events, &job.id, "SFTP session ready");
            run_job(job, sftp.as_ref(), Some(&session), ctx).await
        }
        Err(e) => Err(e),
    };
    match &result {
        Ok(()) => {
            tracing::info!("[sftp] completed id={}", job.id);
            emit_step(events, &job.id, "Transfer completed successfully");
        }
        Err(e) => {
            tracing::error!(
                "[sftp] failed id={} tab={} src={} dest={} — {}",
                job.id,
                job.session_id,
                job.src_path,
                job.dest_path,
                e
            );
            emit_step(events, &job.id, format!("Transfer failed: {e}"));
        }
    }
    result
}

/// `session` is only needed for the optional remote checksum.
async fn run_job<R: RemoteFiles>(
    job: &mut TransferJob,
    remote: &R,
    session: Option<&RushSession>,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    job.src_path = expand_home(&job.src_path);
    job.dest_path = expand_home(&job.dest_path);
    match job.direction {
        TransferDirection::Download => download(job, remote, session, ctx).await,
        TransferDirection::Upload => upload(job, remote, session, ctx).await,
    }
}

/// Looks up the unified session and its lazily-opened SFTP subsystem for a
/// transfer job. Mirrors `ssh/sftp.rs`'s `get_sftp_session_arc`, but also
/// hands back the session itself (needed for `compute_remote_md5`'s exec
/// channel) rather than just the SFTP handle.
fn get_session_and_sftp(
    ssh_state: &SshState,
    session_id: &str,
) -> Result<(Arc<RushSession>, Arc<russh_sftp::client::SftpSession>), String> {
    let session = labonair_ssh_transport::get_session_arc!(ssh_state, session_id);
    let sftp = session
        .sftp
        .get()
        .cloned()
        .ok_or_else(|| "no SFTP session for tab".to_string())?;
    Ok((session, sftp))
}

/// One entry discovered while recursively walking a directory tree for a
/// folder transfer — a relative path (forward-slash joined, relative to the
/// tree's root) plus whether it's itself a directory, and its size (0 for
/// directories). Parent directories always precede their children in the
/// `Vec` returned by `walk_local_tree`/`walk_remote_tree` (a stack-based walk
/// records an entry the moment it's discovered, before ever expanding it), so
/// callers can create directories/files in list order without extra sorting.
struct TreeEntry {
    rel_path: String,
    is_dir: bool,
    size: u64,
}

/// Recursively walks a local directory (used for folder uploads). Iterative
/// (stack-based) rather than a recursive async fn, since Rust async fns
/// can't recurse into themselves without boxing every call.
async fn walk_local_tree(root: &std::path::Path) -> Result<Vec<TreeEntry>, String> {
    let mut out = Vec::new();
    let mut stack: Vec<(String, std::path::PathBuf)> = vec![(String::new(), root.to_path_buf())];
    while let Some((rel_prefix, abs_path)) = stack.pop() {
        let mut rd = tokio::fs::read_dir(&abs_path)
            .await
            .map_err(|e| format!("read_dir({}) failed: {e}", abs_path.display()))?;
        while let Some(entry) = rd.next_entry().await.map_err(|e| e.to_string())? {
            let name = entry.file_name().to_string_lossy().to_string();
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            let file_type = entry.file_type().await.map_err(|e| e.to_string())?;
            // The upload opens the link target, so the size and kind that
            // count are the target's. Links to directories and dangling links
            // are not followed: a directory link can form a cycle.
            let followed = if file_type.is_symlink() {
                match tokio::fs::metadata(entry.path()).await {
                    Ok(meta) if !meta.is_dir() => Some(meta),
                    _ => continue,
                }
            } else {
                None
            };
            if file_type.is_dir() {
                out.push(TreeEntry {
                    rel_path: rel.clone(),
                    is_dir: true,
                    size: 0,
                });
                stack.push((rel, entry.path()));
            } else {
                let meta = match followed {
                    Some(meta) => meta,
                    None => entry.metadata().await.map_err(|e| e.to_string())?,
                };
                out.push(TreeEntry {
                    rel_path: rel,
                    is_dir: false,
                    size: meta.len(),
                });
            }
        }
    }
    Ok(out)
}

/// Recursively walks a remote directory over SFTP (used for folder
/// downloads). Symlinked directories are descended into once per target.
async fn walk_remote_tree<R: RemoteFiles>(
    remote: &R,
    root: &str,
) -> Result<Vec<TreeEntry>, String> {
    let mut out = Vec::new();
    let mut stack: Vec<(String, String)> =
        vec![(String::new(), root.trim_end_matches('/').to_string())];
    // Only symlinked directories can turn this walk into a cycle, so only they
    // pay for the extra realpath round-trip.
    let mut visited_symlink_targets: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    while let Some((rel_prefix, abs_path)) = stack.pop() {
        let entries = remote
            .read_dir(&abs_path)
            .await
            .map_err(|e| format!("readdir({abs_path}) failed: {e}"))?;
        for entry in entries {
            let name = entry.name;
            if !labonair_util::fs::is_safe_component(&name) {
                return Err(format!(
                    "server sent an unsafe file name in {abs_path}: {name:?}"
                ));
            }
            let full_path = entry.path;
            let mut stat = entry.stat;
            let was_symlink = stat.is_symlink;
            // Directory listings are lstat-based: follow the link to learn
            // whether it points at a directory.
            if was_symlink {
                if let Ok(Some(resolved)) = remote.stat(&full_path).await {
                    stat = resolved;
                }
            }
            let rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            if stat.is_dir {
                if was_symlink {
                    let canonical = remote
                        .canonicalize(&full_path)
                        .await
                        .unwrap_or_else(|_| full_path.clone());
                    if !visited_symlink_targets.insert(canonical) {
                        tracing::warn!("[sftp/download] skipping symlink cycle at {full_path} (target already visited)");
                        continue;
                    }
                }
                out.push(TreeEntry {
                    rel_path: rel.clone(),
                    is_dir: true,
                    size: 0,
                });
                stack.push((rel, full_path));
            } else {
                out.push(TreeEntry {
                    rel_path: rel,
                    is_dir: false,
                    size: stat.size,
                });
            }
        }
    }
    Ok(out)
}

/// What to do about an existing destination.
enum Choice {
    Overwrite,
    Skip,
    Rename(String),
}

async fn conflict_choice(job: &TransferJob, ctx: Ctx<'_>) -> Result<Choice, String> {
    emit_step(
        ctx.events,
        &job.id,
        "Destination already exists — waiting for conflict resolution",
    );
    let resolution = tokio::select! {
        _ = ctx.cancel.cancelled() => {
            ctx.conflicts.lock().await.remove(&job.id);
            return Err("cancelled".to_string());
        }
        r = ask_conflict(job, ctx) => r?,
    };
    emit_step(
        ctx.events,
        &job.id,
        format!("Conflict resolved: {resolution:?}"),
    );
    match resolution {
        TransferResolution::Overwrite => Ok(Choice::Overwrite),
        TransferResolution::Skip | TransferResolution::SkipAll => Ok(Choice::Skip),
        TransferResolution::Rename(name) => Ok(Choice::Rename(name)),
        TransferResolution::Abort => Err("aborted: destination already exists".to_string()),
    }
}

fn sibling(path: &str, name: &str) -> String {
    let path = std::path::Path::new(path);
    path.parent()
        .unwrap_or(path)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// Settles the destination of a single-file transfer. `None` means skip.
async fn file_destination(
    job: &mut TransferJob,
    exists: bool,
    ctx: Ctx<'_>,
) -> Result<Option<Existing>, String> {
    if !exists {
        return Ok(Some(Existing::Keep));
    }
    match conflict_choice(job, ctx).await? {
        Choice::Overwrite => Ok(Some(Existing::Replace)),
        Choice::Skip => Ok(None),
        Choice::Rename(name) => {
            job.dest_path = sibling(&job.dest_path, &name);
            Ok(Some(Existing::Keep))
        }
    }
}

/// Byte counters carried across every file of one transfer, so the progress
/// bar covers the whole tree.
struct Progress {
    chunk_buf: Vec<u8>,
    written_total: u64,
    last_emit: std::time::Instant,
    last_bytes: u64,
}

impl Progress {
    fn new(chunk_size: usize) -> Self {
        Self {
            chunk_buf: vec![0u8; chunk_size],
            written_total: 0,
            last_emit: std::time::Instant::now(),
            last_bytes: 0,
        }
    }
}

/// Streams `reader` into `writer` and closes the writer. Every read and write
/// is raced against cancellation so a stalled one can be abandoned.
async fn stream(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
    job: &mut TransferJob,
    progress: &mut Progress,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    loop {
        let n = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err("cancelled".to_string()),
            result = reader.read(&mut progress.chunk_buf) => {
                result.map_err(|e| format!("read({}) failed: {e}", job.src_path))?
            }
        };
        if n == 0 {
            break;
        }
        tokio::select! {
            _ = ctx.cancel.cancelled() => return Err("cancelled".to_string()),
            result = writer.write_all(&progress.chunk_buf[..n]) => {
                result.map_err(|e| format!("write({}) failed: {e}", job.dest_path))?;
            }
        }
        progress.written_total += n as u64;
        job.bytes_transferred = progress.written_total;

        let elapsed = progress.last_emit.elapsed().as_millis();
        if elapsed >= PROGRESS_EMIT_INTERVAL_MS {
            let bytes_delta = job.bytes_transferred - progress.last_bytes;
            job.speed_bps = bytes_delta as f64 / (elapsed as f64 / 1000.0);
            progress.last_bytes = job.bytes_transferred;
            progress.last_emit = std::time::Instant::now();
            emit_progress(ctx.events, job);
        }
    }
    // Drains pending write acks: a server error on the tail of an upload only
    // surfaces here.
    writer
        .shutdown()
        .await
        .map_err(|e| format!("write({}) failed: {e}", job.dest_path))
}

/// One file of a transfer. `checksum` is set for single-file transfers only:
/// hashing every file of a folder would cost one exec channel per file.
struct FileCopy<'a> {
    source: &'a str,
    target: &'a str,
    size: u64,
    existing: Existing,
    checksum: Option<&'a RushSession>,
}

async fn verify_checksum(
    job: &TransferJob,
    session: &RushSession,
    local: &str,
    remote: &str,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    emit_step(ctx.events, &job.id, "Computing MD5 checksum");
    let local_hash =
        compute_local_md5_async(std::path::PathBuf::from(local), ctx.chunk_size()).await?;
    match compute_remote_md5(session, remote).await {
        Some(remote_hash) if remote_hash != local_hash => Err(format!(
            "Transfer failed: MD5 checksum mismatch (remote={remote_hash}, local={local_hash}). File is corrupted."
        )),
        Some(_) => {
            emit_step(ctx.events, &job.id, "MD5 checksum verified — match");
            Ok(())
        }
        None => {
            emit_step(
                ctx.events,
                &job.id,
                "md5sum unavailable on remote — relying on size check only",
            );
            Ok(())
        }
    }
}

/// Remote → local through a `.part` sibling of the target.
async fn download_to<R: RemoteFiles>(
    remote: &R,
    file: FileCopy<'_>,
    job: &mut TransferJob,
    progress: &mut Progress,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    // A symlinked target is written through, not replaced.
    let target = match tokio::fs::symlink_metadata(file.target).await {
        Ok(meta) if meta.is_symlink() => tokio::fs::canonicalize(file.target)
            .await
            .map_err(|e| format!("resolve link({}) failed: {e}", file.target))?
            .to_string_lossy()
            .into_owned(),
        _ => file.target.to_string(),
    };
    let mut reader = remote
        .open_read(file.source)
        .await
        .map_err(|e| format!("open({}) failed: {e}", file.source))?;
    let part = part_path(&target);
    let mut writer = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .await
        .map_err(|e| format!("create({part}) failed: {e}"))?;
    let result = async {
        stream(&mut reader, &mut writer, job, progress, ctx).await?;
        let local_size = tokio::fs::metadata(&part)
            .await
            .map_err(|e| format!("verify metadata({part}) failed: {e}"))?
            .len();
        if local_size != file.size {
            return Err(format!(
                "Transfer failed: Size mismatch (remote={}, local={local_size}).",
                file.size
            ));
        }
        if let Some(session) = file.checksum {
            verify_checksum(job, session, &part, file.source, ctx).await?;
        }
        ctx.check_cancelled()?;
        match tokio::fs::metadata(&target).await {
            Ok(_) if file.existing == Existing::Keep => {
                return Err(format!("{target} already exists"));
            }
            Ok(old) => tokio::fs::set_permissions(&part, old.permissions())
                .await
                .map_err(|e| format!("chmod({part}) failed: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("stat({target}) failed: {e}")),
        }
        tokio::fs::rename(&part, &target)
            .await
            .map_err(|e| format!("rename to {target} failed: {e}"))
    }
    .await;
    if result.is_err() {
        if let Err(e) = tokio::fs::remove_file(&part).await {
            tracing::warn!("[sftp/download] could not remove partial file {part}: {e}");
        }
    }
    result
}

/// Local → remote through a `.part` sibling of the target.
async fn upload_to<R: RemoteFiles>(
    remote: &R,
    file: FileCopy<'_>,
    job: &mut TransferJob,
    progress: &mut Progress,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    let mut reader = tokio::fs::File::open(file.source)
        .await
        .map_err(|e| format!("read local file({}) failed: {e}", file.source))?;
    let target = resolve_link(remote, file.target).await?;
    let part = part_path(&target);
    let mut writer = remote
        .create_new(&part)
        .await
        .map_err(|e| format!("create remote({}) failed: {e}", file.target))?;
    let result = async {
        stream(&mut reader, &mut writer, job, progress, ctx).await?;
        let remote_size = remote
            .stat(&part)
            .await
            .map_err(|e| format!("verify stat({part}) failed: {e}"))?
            .ok_or_else(|| format!("verify stat({part}) failed: file is missing"))?
            .size;
        if remote_size != file.size {
            return Err(format!(
                "Transfer failed: Size mismatch (local={}, remote={remote_size}).",
                file.size
            ));
        }
        if let Some(session) = file.checksum {
            verify_checksum(job, session, file.source, &part, ctx).await?;
        }
        ctx.check_cancelled()?;
        promote(remote, &part, &target, file.existing).await
    }
    .await;
    if result.is_err() {
        drop(writer);
        discard(remote, &part).await;
    }
    result
}

async fn download<R: RemoteFiles>(
    job: &mut TransferJob,
    remote: &R,
    session: Option<&RushSession>,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    let stat = remote
        .stat(&job.src_path)
        .await
        .map_err(|e| format!("stat({}) failed: {e}", job.src_path))?
        .ok_or_else(|| format!("stat({}) failed: no such file", job.src_path))?;
    if stat.is_dir {
        return download_directory(job, remote, ctx).await;
    }
    job.bytes_total = stat.size;

    let exists = tokio::fs::try_exists(&job.dest_path)
        .await
        .map_err(|e| format!("stat({}) failed: {e}", job.dest_path))?;
    let Some(existing) = file_destination(job, exists, ctx).await? else {
        return Ok(());
    };
    let (source, target) = (job.src_path.clone(), job.dest_path.clone());
    let file = FileCopy {
        source: &source,
        target: &target,
        size: stat.size,
        existing,
        checksum: session,
    };
    let mut progress = Progress::new(ctx.chunk_size());
    download_to(remote, file, job, &mut progress, ctx).await
}

async fn upload<R: RemoteFiles>(
    job: &mut TransferJob,
    remote: &R,
    session: Option<&RushSession>,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    let meta = tokio::fs::metadata(&job.src_path)
        .await
        .map_err(|e| format!("read local file({}) failed: {e}", job.src_path))?;
    if meta.is_dir() {
        return upload_directory(job, remote, ctx).await;
    }
    job.bytes_total = meta.len();

    let exists = remote
        .stat(&job.dest_path)
        .await
        .map_err(|e| format!("stat({}) failed: {e}", job.dest_path))?
        .is_some();
    let Some(existing) = file_destination(job, exists, ctx).await? else {
        return Ok(());
    };
    let (source, target) = (job.src_path.clone(), job.dest_path.clone());
    let file = FileCopy {
        source: &source,
        target: &target,
        size: meta.len(),
        existing,
        checksum: session,
    };
    let mut progress = Progress::new(ctx.chunk_size());
    upload_to(remote, file, job, &mut progress, ctx).await
}

/// Configured reaction to one failed file inside a folder transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileErrorPolicy {
    Ask,
    Skip,
    Abort,
}

impl FileErrorPolicy {
    fn from_setting(value: &str) -> Self {
        match value {
            "skip" => Self::Skip,
            "abort" => Self::Abort,
            _ => Self::Ask,
        }
    }
}

/// Folder-transfer bookkeeping. `policy` turns into `Skip` for the rest of
/// this transfer once the user picks "skip all".
struct Folder {
    policy: FileErrorPolicy,
    progress: Progress,
    file_count: u64,
}

impl Folder {
    fn new(ctx: Ctx<'_>) -> Self {
        Self {
            policy: FileErrorPolicy::from_setting(&labonair_util::sync::lock(
                &ctx.settings.on_folder_file_error,
            )),
            progress: Progress::new(ctx.chunk_size()),
            file_count: 0,
        }
    }

    /// Counts a finished file, or decides whether its failure ends the job.
    async fn record(
        &mut self,
        result: Result<(), String>,
        bytes_before: u64,
        job: &mut TransferJob,
        rel_path: &str,
        ctx: Ctx<'_>,
    ) -> Result<(), String> {
        let Err(e) = result else {
            self.file_count += 1;
            return Ok(());
        };
        self.progress.written_total = bytes_before;
        self.progress.last_bytes = self.progress.last_bytes.min(bytes_before);
        job.bytes_transferred = bytes_before;
        ctx.check_cancelled()?;
        match self.policy {
            FileErrorPolicy::Abort => return Err(e),
            FileErrorPolicy::Skip => {}
            FileErrorPolicy::Ask => {
                emit_step(
                    ctx.events,
                    &job.id,
                    format!("Error on {rel_path}: {e} — waiting for resolution"),
                );
                let resolution = tokio::select! {
                    _ = ctx.cancel.cancelled() => {
                        ctx.conflicts.lock().await.remove(&job.id);
                        return Err("cancelled".to_string());
                    }
                    r = ask_file_error(job, ctx, rel_path, &e) => r?,
                };
                match resolution {
                    TransferResolution::Skip => {}
                    TransferResolution::SkipAll => self.policy = FileErrorPolicy::Skip,
                    TransferResolution::Abort
                    | TransferResolution::Overwrite
                    | TransferResolution::Rename(_) => return Err(e),
                }
            }
        }
        job.skipped_count += 1;
        emit_step(
            ctx.events,
            &job.id,
            format!("Skipped (error): {rel_path} — {e}"),
        );
        Ok(())
    }

    fn summary(&self, verb: &str, job: &TransferJob) -> String {
        let skipped = match job.skipped_count {
            0 => String::new(),
            n => format!(", {n} skipped"),
        };
        format!(
            "{verb} {} file{} ({} bytes){skipped}",
            self.file_count,
            if self.file_count == 1 { "" } else { "s" },
            self.progress.written_total,
        )
    }
}

/// Settles the root of a folder transfer, asked once for the whole tree:
/// "overwrite" merges into the existing folder. `None` means skip.
async fn folder_destination(
    job: &mut TransferJob,
    exists: bool,
    ctx: Ctx<'_>,
) -> Result<Option<String>, String> {
    if exists {
        match conflict_choice(job, ctx).await? {
            Choice::Overwrite => {}
            Choice::Skip => return Ok(None),
            Choice::Rename(name) => job.dest_path = sibling(&job.dest_path, &name),
        }
    }
    Ok(Some(job.dest_path.clone()))
}

fn join(root: &str, rel_path: &str) -> String {
    format!("{}/{rel_path}", root.trim_end_matches('/'))
}

fn scanned(job: &mut TransferJob, entries: &[TreeEntry], ctx: Ctx<'_>) {
    job.bytes_total = entries.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
    emit_step(
        ctx.events,
        &job.id,
        format!(
            "Found {} entries ({} bytes)",
            entries.len(),
            job.bytes_total
        ),
    );
}

async fn download_directory<R: RemoteFiles>(
    job: &mut TransferJob,
    remote: &R,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    let entries = walk_remote_tree(remote, &job.src_path).await?;
    scanned(job, &entries, ctx);

    let exists = tokio::fs::try_exists(&job.dest_path)
        .await
        .map_err(|e| format!("stat({}) failed: {e}", job.dest_path))?;
    let Some(dest_root) = folder_destination(job, exists, ctx).await? else {
        return Ok(());
    };
    tokio::fs::create_dir_all(&dest_root)
        .await
        .map_err(|e| format!("mkdir({dest_root}) failed: {e}"))?;

    let mut folder = Folder::new(ctx);
    for entry in &entries {
        ctx.check_cancelled()?;
        let local_path = join(&dest_root, &entry.rel_path);
        let remote_path = join(&job.src_path, &entry.rel_path);
        if entry.is_dir {
            tokio::fs::create_dir_all(&local_path)
                .await
                .map_err(|e| format!("mkdir({local_path}) failed: {e}"))?;
            continue;
        }
        emit_step(
            ctx.events,
            &job.id,
            format!("Downloading {}", entry.rel_path),
        );
        let file = FileCopy {
            source: &remote_path,
            target: &local_path,
            size: entry.size,
            existing: Existing::Replace,
            checksum: None,
        };
        let before = folder.progress.written_total;
        let result = download_to(remote, file, job, &mut folder.progress, ctx).await;
        folder
            .record(result, before, job, &entry.rel_path, ctx)
            .await?;
    }
    emit_step(ctx.events, &job.id, folder.summary("Downloaded", job));
    Ok(())
}

/// Creates a remote directory; an existing directory is fine.
async fn ensure_remote_dir<R: RemoteFiles>(remote: &R, path: &str) -> Result<(), String> {
    let Err(e) = remote.mkdir(path).await else {
        return Ok(());
    };
    match remote.stat(path).await {
        Ok(Some(stat)) if stat.is_dir => Ok(()),
        _ => Err(format!("mkdir({path}) failed: {e}")),
    }
}

async fn upload_directory<R: RemoteFiles>(
    job: &mut TransferJob,
    remote: &R,
    ctx: Ctx<'_>,
) -> Result<(), String> {
    let entries = walk_local_tree(std::path::Path::new(&job.src_path)).await?;
    scanned(job, &entries, ctx);

    let exists = remote
        .stat(&job.dest_path)
        .await
        .map_err(|e| format!("stat({}) failed: {e}", job.dest_path))?
        .is_some();
    let Some(dest_root) = folder_destination(job, exists, ctx).await? else {
        return Ok(());
    };
    ensure_remote_dir(remote, &dest_root).await?;

    let mut folder = Folder::new(ctx);
    for entry in &entries {
        ctx.check_cancelled()?;
        let local_path = join(&job.src_path, &entry.rel_path);
        let remote_path = join(&dest_root, &entry.rel_path);
        if entry.is_dir {
            ensure_remote_dir(remote, &remote_path).await?;
            continue;
        }
        emit_step(ctx.events, &job.id, format!("Uploading {}", entry.rel_path));
        let file = FileCopy {
            source: &local_path,
            target: &remote_path,
            size: entry.size,
            existing: Existing::Replace,
            checksum: None,
        };
        let before = folder.progress.written_total;
        let result = upload_to(remote, file, job, &mut folder.progress, ctx).await;
        folder
            .record(result, before, job, &entry.rel_path, ctx)
            .await?;
    }
    emit_step(ctx.events, &job.id, folder.summary("Uploaded", job));
    Ok(())
}

/// Configured answer to an existing destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConflictPolicy {
    Ask,
    Overwrite,
    Skip,
}

impl ConflictPolicy {
    fn from_setting(value: &str) -> Self {
        match value {
            "overwrite" => Self::Overwrite,
            "skip" => Self::Skip,
            _ => Self::Ask,
        }
    }
}

async fn ask_conflict(job: &TransferJob, ctx: Ctx<'_>) -> Result<TransferResolution, String> {
    let policy = ConflictPolicy::from_setting(&labonair_util::sync::lock(
        &ctx.settings.default_conflict_resolution,
    ));
    match policy {
        ConflictPolicy::Overwrite => return Ok(TransferResolution::Overwrite),
        ConflictPolicy::Skip => return Ok(TransferResolution::Skip),
        ConflictPolicy::Ask => {}
    }
    prompt(
        job,
        ctx,
        "file_conflict",
        serde_json::json!({
            "job_id": job.id,
            "src_path": job.src_path,
            "dest_path": job.dest_path,
        }),
    )
    .await
}

/// Parallel to [`ask_conflict`] for a failed file inside a folder transfer.
async fn ask_file_error(
    job: &TransferJob,
    ctx: Ctx<'_>,
    rel_path: &str,
    error: &str,
) -> Result<TransferResolution, String> {
    prompt(
        job,
        ctx,
        "file_error",
        serde_json::json!({
            "job_id": job.id,
            "path": rel_path,
            "error": error,
        }),
    )
    .await
}

/// Parks the job until a resolution arrives for it.
async fn prompt(
    job: &TransferJob,
    ctx: Ctx<'_>,
    event: &str,
    payload: serde_json::Value,
) -> Result<TransferResolution, String> {
    let (tx, rx) = tokio::sync::oneshot::channel::<TransferResolution>();
    ctx.conflicts.lock().await.insert(job.id.clone(), tx);
    ctx.events.emit(event, payload)?;
    rx.await
        .map_err(|_| "resolution channel closed".to_string())
}

#[cfg(test)]
mod tests;
