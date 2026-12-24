// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Wire protocol between the app and the detached session host (ADR 0006).
//!
//! A connection is a stream of length-prefixed frames, all integers
//! little-endian:
//!
//! * **data frame** (hot path, no serialization):
//!   `kind:u8 | session:u64 | len:u32 | bytes` — [`DataKind::Output`],
//!   [`DataKind::SequencedInput`], [`DataKind::Snapshot`], [`DataKind::Resync`].
//! * **control frame**: `0x80 | len:u32 | JSON` — one [`Message`].
//!
//! The protocol is additive: new control messages are new [`Message`]
//! variants; a peer that does not know one decodes it as [`Message::Unknown`]
//! and ignores it.
//!
//! Compatibility is one number, [`API_REVISION`]: equal means compatible,
//! anything else gets the restricted recovery requests (ADR 0006). The
//! handshake itself must stay readable across revisions, so every field added
//! to [`Hello`] or [`HelloAck`] is optional.

use std::io::{self, Read};

pub use crate::skew::SkewDirection;
use labonair_layout::tree_intent::TreeIntent;
use labonair_workspace_storage::{
    ChangeBatch, CommittedChange, LeaveOutcome, SpaceId, SpaceSummary, StoredSpace, TabId,
    WorkspaceChange, WorkspaceInstanceId,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Revision of the app <-> host API. Raise it for every change of a message,
/// a wire type or their meaning; `scripts/lint-repo.py` enforces the review.
pub const API_REVISION: u32 = 18;

/// Largest accepted frame payload. Bigger frames are a protocol error.
pub const MAX_FRAME_LEN: usize = 32 * 1024 * 1024;

/// Bus event (payload `null`): the daemon starts a full forward replay; drop
/// the cached forwards.
pub const FORWARD_RESET: &str = "forward_reset";
/// Bus event, payload `ForwardInfo` (origin always `Daemon`): a forward was
/// added or changed.
pub const FORWARD_CHANGED: &str = "forward_changed";
/// Bus event, payload `{ "id": "<forward id>" }`: a forward is gone.
pub const FORWARD_REMOVED: &str = "forward_removed";

/// Wire id of a hosted session (unique within one daemon lifetime).
pub type SessionId = u64;

/// Opaque identity for one view attached to a hosted terminal session.
///
/// It is stable across socket reconnects so the host can deduplicate input
/// frames that were accepted just before a connection failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TerminalAttachmentId(pub [u8; 16]);

impl TerminalAttachmentId {
    pub fn new() -> Self {
        Self(*uuid::Uuid::new_v4().as_bytes())
    }
}

impl Default for TerminalAttachmentId {
    fn default() -> Self {
        Self::new()
    }
}

const CONTROL_TAG: u8 = 0x80;
const DATA_HEADER_LEN: usize = 1 + 8 + 4;
const CONTROL_HEADER_LEN: usize = 1 + 4;

/// Kind of a raw-bytes frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DataKind {
    /// Daemon -> client: live PTY output.
    Output = 0x01,
    /// Daemon -> client: emulator state as escape sequences, sent right after
    /// [`Message::Attached`]. Feed into a fresh emulator of the attach size.
    Snapshot = 0x03,
    /// Daemon -> client: the client fell behind and live output was dropped;
    /// reset the local emulator, feed this snapshot, then continue with live
    /// [`DataKind::Output`].
    Resync = 0x04,
    /// Client -> daemon: sequenced input, prefixed by a 16-byte attachment id
    /// and a little-endian u64 sequence number.
    SequencedInput = 0x05,
}

impl DataKind {
    fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0x01 => Self::Output,
            0x03 => Self::Snapshot,
            0x04 => Self::Resync,
            0x05 => Self::SequencedInput,
            _ => return None,
        })
    }
}

/// One frame on the wire.
#[allow(
    clippy::large_enum_variant,
    reason = "control messages are rare; boxing would only make the client API clumsy"
)]
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Data {
        kind: DataKind,
        session: SessionId,
        data: Vec<u8>,
    },
    Control(Message),
}

/// Why a frame could not be encoded or decoded.
#[derive(Debug)]
pub enum ProtocolError {
    UnknownFrameType(u8),
    /// A frame announced a payload larger than [`MAX_FRAME_LEN`].
    Oversize(usize),
    /// The control payload was not valid JSON for [`Message`].
    Json(serde_json::Error),
    Io(io::Error),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownFrameType(t) => write!(f, "unknown frame type 0x{t:02x}"),
            Self::Oversize(n) => write!(f, "frame of {n} bytes exceeds {MAX_FRAME_LEN}"),
            Self::Json(e) => write!(f, "invalid control frame: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<io::Error> for ProtocolError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Append a data frame (`header + bytes`) to `out` without an intermediate
/// copy of `data`.
pub fn encode_data(kind: DataKind, session: SessionId, data: &[u8], out: &mut Vec<u8>) {
    out.reserve(DATA_HEADER_LEN + data.len());
    out.push(kind as u8);
    out.extend_from_slice(&session.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

/// Build a data frame as one buffer.
pub fn data_frame(kind: DataKind, session: SessionId, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DATA_HEADER_LEN + data.len());
    encode_data(kind, session, data, &mut out);
    out
}

/// Build an input frame. `sequence` starts at one and is contiguous per
/// attachment. The payload after the header is opaque terminal input.
pub fn sequenced_input_frame(
    session: SessionId,
    attachment: TerminalAttachmentId,
    sequence: u64,
    input: &[u8],
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(24 + input.len());
    payload.extend_from_slice(&attachment.0);
    payload.extend_from_slice(&sequence.to_le_bytes());
    payload.extend_from_slice(input);
    data_frame(DataKind::SequencedInput, session, &payload)
}

/// Decode an input payload. Rejects truncated attachment/sequence
/// headers before exposing any bytes to the PTY.
pub fn decode_sequenced_input(payload: &[u8]) -> Option<(TerminalAttachmentId, u64, &[u8])> {
    if payload.len() < 24 {
        return None;
    }
    let mut attachment = [0; 16];
    attachment.copy_from_slice(&payload[..16]);
    let mut sequence = [0; 8];
    sequence.copy_from_slice(&payload[16..24]);
    Some((
        TerminalAttachmentId(attachment),
        u64::from_le_bytes(sequence),
        &payload[24..],
    ))
}

/// Append a control frame to `out`.
pub fn encode_control(message: &Message, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
    let json = serde_json::to_vec(message).map_err(ProtocolError::Json)?;
    if json.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::Oversize(json.len()));
    }
    out.reserve(CONTROL_HEADER_LEN + json.len());
    out.push(CONTROL_TAG);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    Ok(())
}

/// Build a control frame as one buffer.
pub fn control_frame(message: &Message) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::new();
    encode_control(message, &mut out)?;
    Ok(out)
}

impl Frame {
    /// Append this frame to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        match self {
            Frame::Data {
                kind,
                session,
                data,
            } => {
                if data.len() > MAX_FRAME_LEN {
                    return Err(ProtocolError::Oversize(data.len()));
                }
                encode_data(*kind, *session, data, out);
                Ok(())
            }
            Frame::Control(message) => encode_control(message, out),
        }
    }

    /// Decode one frame from the front of `buf`. `Ok(None)` means the buffer
    /// holds only a partial frame (read more); otherwise the frame and the
    /// number of bytes it consumed. An oversize length is rejected from the
    /// header alone, before the payload is buffered.
    pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>, ProtocolError> {
        let Some(&tag) = buf.first() else {
            return Ok(None);
        };
        if tag == CONTROL_TAG {
            let Some(&len) = buf[1..].first_chunk::<4>() else {
                return Ok(None);
            };
            let len = u32::from_le_bytes(len) as usize;
            check_len(len)?;
            let total = CONTROL_HEADER_LEN + len;
            if buf.len() < total {
                return Ok(None);
            }
            let message = parse_control(&buf[CONTROL_HEADER_LEN..total])?;
            return Ok(Some((Frame::Control(message), total)));
        }
        let kind = DataKind::from_byte(tag).ok_or(ProtocolError::UnknownFrameType(tag))?;
        let Some(&header) = buf[1..].first_chunk::<12>() else {
            return Ok(None);
        };
        let (session, len) = split_data_header(header);
        check_len(len)?;
        let total = DATA_HEADER_LEN + len;
        if buf.len() < total {
            return Ok(None);
        }
        let data = buf[DATA_HEADER_LEN..total].to_vec();
        Ok(Some((
            Frame::Data {
                kind,
                session,
                data,
            },
            total,
        )))
    }
}

fn check_len(len: usize) -> Result<(), ProtocolError> {
    if len > MAX_FRAME_LEN {
        Err(ProtocolError::Oversize(len))
    } else {
        Ok(())
    }
}

fn parse_control(json: &[u8]) -> Result<Message, ProtocolError> {
    serde_json::from_slice(json).map_err(ProtocolError::Json)
}

/// Read one frame from an async stream. `Ok(None)` on a clean EOF at a frame
/// boundary.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Frame>, ProtocolError> {
    let mut tag = [0u8; 1];
    if reader.read(&mut tag).await? == 0 {
        return Ok(None);
    }
    if tag[0] == CONTROL_TAG {
        let mut len = [0u8; 4];
        reader.read_exact(&mut len).await?;
        let len = u32::from_le_bytes(len) as usize;
        check_len(len)?;
        let mut json = vec![0u8; len];
        reader.read_exact(&mut json).await?;
        return Ok(Some(Frame::Control(parse_control(&json)?)));
    }
    let kind = DataKind::from_byte(tag[0]).ok_or(ProtocolError::UnknownFrameType(tag[0]))?;
    let mut header = [0u8; 12];
    reader.read_exact(&mut header).await?;
    let (session, len) = split_data_header(header);
    check_len(len)?;
    let mut data = vec![0u8; len];
    reader.read_exact(&mut data).await?;
    Ok(Some(Frame::Data {
        kind,
        session,
        data,
    }))
}

/// Split the 12 header bytes after a data tag into `(session, payload length)`.
fn split_data_header(header: [u8; 12]) -> (u64, usize) {
    let [s0, s1, s2, s3, s4, s5, s6, s7, l0, l1, l2, l3] = header;
    (
        u64::from_le_bytes([s0, s1, s2, s3, s4, s5, s6, s7]),
        u32::from_le_bytes([l0, l1, l2, l3]) as usize,
    )
}

/// Blocking twin of [`read_frame`] for non-async clients.
pub fn read_frame_blocking<R: Read>(reader: &mut R) -> Result<Option<Frame>, ProtocolError> {
    let mut tag = [0u8; 1];
    if reader.read(&mut tag)? == 0 {
        return Ok(None);
    }
    if tag[0] == CONTROL_TAG {
        let mut len = [0u8; 4];
        reader.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        check_len(len)?;
        let mut json = vec![0u8; len];
        reader.read_exact(&mut json)?;
        return Ok(Some(Frame::Control(parse_control(&json)?)));
    }
    let kind = DataKind::from_byte(tag[0]).ok_or(ProtocolError::UnknownFrameType(tag[0]))?;
    let mut header = [0u8; 12];
    reader.read_exact(&mut header)?;
    let (session, len) = split_data_header(header);
    check_len(len)?;
    let mut data = vec![0u8; len];
    reader.read_exact(&mut data)?;
    Ok(Some(Frame::Data {
        kind,
        session,
        data,
    }))
}

// ── Control messages ─────────────────────────────────────────────────────────

/// A control message. Direction is by convention (see each variant); one enum
/// keeps additions (SSH/SFTP/transfer RPC) a matter of adding variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "rare control frames, see `Frame`"
)]
pub enum Message {
    /// Liveness probe, answered by [`Message::Pong`].
    Ping,
    Pong,
    /// Pushed to every client before a requested stop, so none of them treats
    /// the closed connection as a crash.
    Stopping,
    // client -> daemon
    /// First frame of every connection.
    Hello(Hello),
    /// Spawn a session. Answered by [`Message::Created`] or [`Message::Error`]
    /// carrying the same `req_id`. The creating client is NOT attached yet.
    CreateSession {
        req_id: u64,
        /// Client-chosen id; the daemon allocates one when `None`.
        #[serde(default)]
        id: Option<SessionId>,
        options: CreateOptions,
        /// Palette for the shadow emulator; xterm defaults when `None`.
        #[serde(default)]
        colors: Option<WireColors>,
    },
    /// Attach without replacing other clients. V2 clients provide a stable
    /// `attachment_id` to resume input acknowledgement after reconnect.
    Attach {
        session: SessionId,
        cols: u16,
        rows: u16,
        attachment_id: TerminalAttachmentId,
    },
    /// Stop receiving output; the session keeps running.
    Detach {
        session: SessionId,
    },
    Resize {
        session: SessionId,
        cols: u16,
        rows: u16,
    },
    /// Ask to become the one view allowed to resize the shared PTY.
    RequestResizeControl {
        session: SessionId,
    },
    /// Terminate the session and forget it (closing a tab).
    Kill {
        session: SessionId,
    },
    /// v4 clients set `req_id`; the daemon echoes it in [`Message::Sessions`].
    ListSessions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        req_id: Option<u64>,
    },
    /// List sensitive OSC 7577 reports for one local pane. Kept separate from
    /// session enumeration and available only to the same local app client.
    ListProgramResumeReports {
        req_id: u64,
        session: SessionId,
    },
    ClearProgramResumeReport {
        req_id: u64,
        session: SessionId,
        owner_pid: u32,
    },
    /// Acknowledge an exited session so the daemon forgets it.
    Ack {
        session: SessionId,
    },
    /// Kill every session and stop the daemon ("Quit and stop all sessions").
    Shutdown,
    /// Stop the daemon only if it holds no session, connection, transfer or
    /// forward; otherwise ignored (replacement of a stale host, ADR 0006).
    ShutdownIfIdle,

    // daemon -> client
    HelloAck(HelloAck),
    Created {
        req_id: u64,
        session: SessionId,
    },
    Attached {
        session: SessionId,
        cols: u16,
        rows: u16,
        attachment_id: TerminalAttachmentId,
        attached_count: u32,
        #[serde(default)]
        resize_controller: Option<TerminalAttachmentId>,
        acknowledged_input_sequence: u64,
    },
    /// The active view count or resize controller changed.
    AttachmentState {
        session: SessionId,
        attached_count: u32,
        resize_controller: Option<TerminalAttachmentId>,
    },
    /// Cumulative acknowledgement that input entered the ordered PTY queue.
    InputAck {
        session: SessionId,
        attachment_id: TerminalAttachmentId,
        sequence: u64,
    },
    /// Input was not accepted; the client must retain it and surface the
    /// reason rather than silently discarding it.
    InputRejected {
        session: SessionId,
        attachment_id: TerminalAttachmentId,
        sequence: u64,
        reason: String,
    },
    Sessions {
        /// Echo of [`Message::ListSessions::req_id`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        req_id: Option<u64>,
        sessions: Vec<SessionInfo>,
    },
    ProgramResumeReports {
        req_id: u64,
        reports: Vec<labonair_terminal_core::resume_protocol::ResumeReport>,
    },
    ProgramResumeCleared {
        req_id: u64,
    },
    Event {
        session: SessionId,
        event: SessionEvent,
    },
    /// Private, typed OSC 7577 result for the owning local app. Resume command
    /// contents never enter `SessionEvent` or the general bus.
    ProgramResumeUpdate {
        session: SessionId,
        result: ProgramResumeResult,
    },
    /// A program asked for a notification (OSC 9 / 777). Sent only to the
    /// attachment holding the resize lease.
    TerminalNotification {
        session: SessionId,
        #[serde(default)]
        title: Option<String>,
        body: String,
    },
    /// The child exited; the session stays as `Exited` until [`Message::Ack`].
    SessionExited {
        session: SessionId,
        exit_code: Option<i32>,
    },
    /// The daemon stopped sending output for this session to this client.
    Detached {
        session: SessionId,
        reason: DetachReason,
    },
    Error {
        #[serde(default)]
        req_id: Option<u64>,
        #[serde(default)]
        session: Option<SessionId>,
        /// What the error means; omitted when `Unknown`.
        #[serde(default, skip_serializing_if = "ErrorKind::is_unknown")]
        kind: ErrorKind,
        message: String,
    },

    // SSH / SFTP / transfers (client -> daemon)
    /// Request/response call into the SSH, SFTP or transfer services. Answered
    /// by [`Message::RpcOk`] or [`Message::RpcErr`] with the same `req_id`.
    /// Calls may be answered out of order (a connect can take minutes while
    /// it waits for a host-key decision).
    Rpc {
        req_id: u64,
        call: RpcCall,
    },

    // SSH / SFTP / transfers (daemon -> client)
    RpcOk {
        req_id: u64,
        value: RpcValue,
    },
    RpcErr {
        req_id: u64,
        error: WireError,
    },
    /// A service event, in the shape of the in-process event bus
    /// (`labonair_events::RawEvent`): SSH connection events
    /// (`ssh_connect_log`, `known_hosts_warning`, `hop_prompt`, `auth_required`,
    /// `passphrase_required`, `session_established`, `ssh_connection_lost`,
    /// `sftp_ready`) and transfer events (`transfer_progress`,
    /// `transfer_step`, `file_conflict`, `file_error`). Only sent to
    /// connections that called [`RpcCall::SubscribeEvents`]. The app side
    /// re-emits them on a local bus, so `SshEventSourceAdapter` and
    /// `TransferEventSourceAdapter` work unchanged.
    BusEvent {
        name: String,
        payload: serde_json::Value,
    },
    /// The SSH connection behind a hosted SSH session dropped (TCP loss,
    /// sleep, server hang-up, or the remote shell ended). `reason` is the
    /// humanized text. The session stays listed as `Exited` until
    /// [`Message::Ack`]; the daemon never reconnects on its own.
    ConnectionLost {
        session: SessionId,
        reason: String,
    },

    // Workspace Spaces (client -> daemon). Leases are bound to the connection
    // (ADR 0007): the daemon releases them when the connection closes.
    /// Claim the startup Space for this connection (`restore` as in
    /// `WorkspaceStorage::claim_startup`). Answered by [`Message::WorkspaceClaimed`].
    WorkspaceClaim {
        req_id: u64,
        instance_id: WorkspaceInstanceId,
        restore: bool,
    },
    /// Move this connection's lease to an existing Space (also an occupied one).
    /// Answered by [`Message::WorkspaceClaimed`].
    WorkspaceJoin {
        req_id: u64,
        space_id: SpaceId,
    },
    /// Create an empty Space and move this connection's lease to it.
    /// Answered by [`Message::WorkspaceClaimed`].
    WorkspaceCreateSpace {
        req_id: u64,
    },
    WorkspaceListSpaces {
        req_id: u64,
    },
    /// Move a Space in the shared catalog; the connection must hold any
    /// Workspace lease. Answered with the ordered `WorkspaceSpaces` list.
    WorkspaceReorderSpace {
        req_id: u64,
        space_id: SpaceId,
        position: u32,
    },
    /// Read one Space's full snapshot without joining it: no lease needed,
    /// the Space's revision and participants stay unchanged and it is not
    /// marked used. Answered by [`Message::WorkspaceClaimed`] with
    /// `generation` 0 (no lease is granted).
    WorkspaceReadSpace {
        req_id: u64,
        space_id: SpaceId,
    },
    /// Delete a Space whoever holds it, this connection included; every
    /// holder loses its lease. The connection must hold some lease. Answered
    /// by [`Message::WorkspaceLeft`] with `Deleted`.
    WorkspaceDeleteSpace {
        req_id: u64,
        space_id: SpaceId,
    },
    /// Commit one change at `expected_revision`; the connection must hold the
    /// lease on `space_id`.
    WorkspaceApply {
        req_id: u64,
        space_id: SpaceId,
        expected_revision: u64,
        change: WorkspaceChange,
    },
    /// Atomically move a tab from the held Space to another existing Space.
    /// The caller's source lease authorizes both change-log entries.
    WorkspaceMoveTab {
        req_id: u64,
        source_space: SpaceId,
        expected_source_revision: u64,
        destination_space: SpaceId,
        tab_id: TabId,
        position: u32,
    },
    /// Apply a pane-tree intent to one tab at `expected_revision`; the
    /// connection must hold the lease on `space_id`. The host commits the
    /// result as `UpdateTab` (or `RemoveTab` when the last pane closed) and
    /// answers [`Message::WorkspaceApplied`].
    WorkspaceTreeIntent {
        req_id: u64,
        space_id: SpaceId,
        tab_id: TabId,
        expected_revision: u64,
        intent: TreeIntent,
    },
    /// Leave the held Space, deleting it when nobody else is in it.
    WorkspaceLeave {
        req_id: u64,
    },
    /// Scrollback keys referenced by persisted tabs of every Space, ignoring
    /// the tab `except` (space, tab) when given. Answered by
    /// [`Message::WorkspaceScrollbackKeys`]; needs no lease.
    WorkspaceScrollbackRefs {
        req_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        except: Option<(SpaceId, TabId)>,
    },

    // Workspace Spaces (daemon -> client)
    WorkspaceClaimed {
        req_id: u64,
        space: StoredSpace,
        generation: u64,
    },
    WorkspaceSpaces {
        req_id: u64,
        spaces: Vec<SpaceSummary>,
    },
    WorkspaceApplied {
        req_id: u64,
        committed: CommittedChange,
    },
    WorkspaceMovedTab {
        req_id: u64,
        source: CommittedChange,
        destination: CommittedChange,
    },
    WorkspaceLeft {
        req_id: u64,
        outcome: LeaveOutcome,
    },
    WorkspaceScrollbackKeys {
        req_id: u64,
        keys: Vec<String>,
    },
    /// Pushed to every connection holding a lease on `space_id` (the author
    /// included) after a successful [`Message::WorkspaceApply`].
    WorkspaceChanged {
        space_id: SpaceId,
        batch: ChangeBatch,
    },

    /// Pushed to every connection that holds a Workspace lease whenever the
    /// Space catalog changes (create, delete, rename, tab changes, participant
    /// join/leave/disconnect). Carries the complete current list.
    WorkspaceSpacesChanged {
        spaces: Vec<SpaceSummary>,
    },

    /// A message from a newer peer that this build does not know. Ignore it.
    #[serde(other)]
    Unknown,
}

/// Meaning of a [`Message::Error`] (ADR 0006).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Not classified (every error from a v<4 daemon).
    #[default]
    Unknown,
    /// The daemon does not know the session: it is gone.
    Gone,
    /// The request was refused (no resize lease, queue full, not attached,
    /// session still running ...); the session itself is fine.
    Rejected,
    /// Workspace: the Space moved past `expected_revision`.
    WorkspaceConflict,
    /// Workspace: this connection does not hold the lease it needs.
    WorkspaceLeaseLost,
    /// Workspace: the Space does not exist.
    WorkspaceSpaceNotFound,
    /// Workspace: another connection holds the Space.
    WorkspaceSpaceOccupied,
}

impl ErrorKind {
    fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }
}

/// Version handshake sent by the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    #[serde(default)]
    pub revision: u32,
    #[serde(default)]
    pub build_id: String,
    /// Default daemon-side scrollback (lines) for sessions created without an
    /// explicit `scrollback`; also bounds snapshots.
    #[serde(default)]
    pub scrollback_lines: Option<u32>,
    /// The client wants the host to exit when the last client closes (the
    /// `general.serverLifetime = tiedToApp` setting, ADR 0007). The host acts
    /// on it only if it was the last client and asked for it.
    #[serde(default)]
    pub tied_to_app: bool,
}

impl Hello {
    /// The handshake for this build.
    pub fn current(build_id: impl Into<String>, scrollback_lines: Option<u32>) -> Self {
        Self {
            revision: API_REVISION,
            build_id: build_id.into(),
            scrollback_lines,
            tied_to_app: false,
        }
    }

    /// The same handshake with the lifetime preference set.
    pub fn tied_to_app(mut self, tied: bool) -> Self {
        self.tied_to_app = tied;
        self
    }
}

/// Daemon answer to [`Hello`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloAck {
    #[serde(default)]
    pub revision: u32,
    #[serde(default)]
    pub build_id: String,
    #[serde(default)]
    pub pid: u32,
    /// Both sides speak the same [`API_REVISION`]. When `false` the daemon
    /// only serves listing, killing and stopping, so the app can offer a
    /// restart.
    #[serde(default)]
    pub compatible: bool,
    #[serde(default)]
    pub session_count: u32,
    /// The daemon sends [`Message::TerminalNotification`].
    #[serde(default)]
    pub terminal_notifications: bool,
    /// Daemon start, Unix milliseconds. With `pid` it identifies one daemon
    /// lifetime (session ids restart with each).
    #[serde(default)]
    pub started_at: u64,
    /// Content hash of the daemon binary (ADR 0006).
    #[serde(default)]
    pub helper_hash: Option<String>,
}

/// Upper bound for daemon-side scrollback per session; equals the maximum of
/// the `terminal.detachedScrollbackLines` setting (ADR 0006).
pub const MAX_SCROLLBACK_LINES: u32 = 200_000;

/// Clamp a requested scrollback to `1..=MAX_SCROLLBACK_LINES`.
pub fn clamp_scrollback(lines: u32) -> usize {
    lines.clamp(1, MAX_SCROLLBACK_LINES) as usize
}

/// Everything needed to spawn a session. The environment is exactly `env`:
/// the daemon never passes its own on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CreateOptions {
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub startup_command: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// Opaque tag the app uses to match sessions to panes on reconcile.
    pub pane_tag: Option<String>,
    pub label: Option<String>,
    /// Daemon-side scrollback lines for this session.
    pub scrollback: Option<u32>,
    /// Block-terminal mode (`LABONAIR_BLOCKS=1`).
    pub blocks: bool,
    /// Key (36-char uuid, usually the pane's session id) under which the
    /// daemon persists scrollback on SIGTERM. Derived from the wire id when
    /// `None`.
    pub persist_key: Option<String>,
    /// Previously persisted scrollback (ANSI text) the daemon feeds into the
    /// shadow emulator before the shell starts, so a restored pane keeps its
    /// history above the new prompt.
    pub replay_scrollback: Option<String>,
}

/// Serializable mirror of the engine palette (`TerminalColors`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireColors {
    pub background: [u8; 3],
    pub foreground: [u8; 3],
    pub bright_foreground: [u8; 3],
    pub dim_foreground: [u8; 3],
    pub cursor: [u8; 3],
    pub cursor_text: [u8; 3],
    pub selection: [u8; 3],
    pub selection_alpha: f32,
    pub normal: [[u8; 3]; 8],
    pub bright: [[u8; 3]; 8],
    pub dim: [[u8; 3]; 8],
}

fn rgb(c: [u8; 3]) -> labonair_terminal_core::Rgb {
    labonair_terminal_core::Rgb {
        r: c[0],
        g: c[1],
        b: c[2],
    }
}

fn arr(c: labonair_terminal_core::Rgb) -> [u8; 3] {
    [c.r, c.g, c.b]
}

impl From<&labonair_terminal_core::TerminalColors> for WireColors {
    fn from(c: &labonair_terminal_core::TerminalColors) -> Self {
        Self {
            background: arr(c.background),
            foreground: arr(c.foreground),
            bright_foreground: arr(c.bright_foreground),
            dim_foreground: arr(c.dim_foreground),
            cursor: arr(c.cursor),
            cursor_text: arr(c.cursor_text),
            selection: arr(c.selection),
            selection_alpha: c.selection_alpha,
            normal: c.normal.map(arr),
            bright: c.bright.map(arr),
            dim: c.dim.map(arr),
        }
    }
}

impl From<&WireColors> for labonair_terminal_core::TerminalColors {
    fn from(c: &WireColors) -> Self {
        Self {
            background: rgb(c.background),
            foreground: rgb(c.foreground),
            bright_foreground: rgb(c.bright_foreground),
            dim_foreground: rgb(c.dim_foreground),
            cursor: rgb(c.cursor),
            cursor_text: rgb(c.cursor_text),
            selection: rgb(c.selection),
            selection_alpha: c.selection_alpha,
            normal: c.normal.map(rgb),
            bright: c.bright.map(rgb),
            dim: c.dim.map(rgb),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Running,
    Exited,
}

/// One row of [`Message::Sessions`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: SessionId,
    pub pane_tag: Option<String>,
    pub label: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub status: SessionStatus,
    pub exit_code: Option<i32>,
    /// A client is currently attached.
    pub attached: bool,
    /// Number of currently attached views.
    pub attached_count: u32,
    /// Opaque attachment that currently owns PTY resize control.
    #[serde(default)]
    pub resize_controller: Option<TerminalAttachmentId>,
    pub cols: u16,
    pub rows: u16,
    /// Name of the foreground job when it is not the shell (resume hook).
    #[serde(default)]
    pub foreground: Option<String>,
    /// Key under which scrollback is persisted on SIGTERM.
    pub persist_key: String,
    /// The host recreated this session from its snapshot after a restart
    /// (ADR 0008); `pane_tag` is the restore key.
    #[serde(default)]
    pub restored: bool,
}

/// Semantic session events mirrored to the attached client (the client's own
/// emulator derives the same from the byte stream; these are for convenience).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum SessionEvent {
    Title { title: Option<String> },
    Cwd { cwd: String },
    PromptStart,
    PromptEnd,
    CommandStart { command: Option<String> },
    CommandFinished { exit_code: Option<i32> },
    Bell,
}

/// A report lifecycle update kept separate from public session and automation
/// events because its accepted form contains sensitive command arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProgramResumeResult {
    Accepted {
        report: labonair_terminal_core::resume_protocol::ResumeReport,
    },
    Rejected {
        owner_pid: Option<u32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DetachReason {
    /// The daemon is shutting down.
    Shutdown,
    /// Reserved: the client could not keep up even after resync.
    Overflow,
}

mod ssh;
pub use ssh::*;

#[cfg(test)]
mod tests;
