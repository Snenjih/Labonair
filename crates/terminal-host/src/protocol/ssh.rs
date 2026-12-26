// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Wire types for the SSH, SFTP and transfer RPCs the daemon serves.

use super::*;

// ── SSH / SFTP / transfers ───────────────────────────────────────────────────
//
// The daemon runs the concrete SSH stack; these types let a thin app-side
// proxy implement every method of `SshConnectionService`, `SshPtyService`,
// `SshRemoteCommandService`, `SshRemoteFileService`, `SshForwardService`,
// `SftpSessionService`, `SftpBrowserService` and `TransferService` 1:1.

/// A secret the daemon keeps in RAM only (the app resolved it from its own
/// store). Never serialized to disk, never logged: `Debug` redacts the value.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretEntry {
    /// Secret-store namespace, e.g. `labonair-app` (host password) or
    /// `labonair-cred` (credential secret).
    pub service: String,
    /// Account within the namespace: the host id or credential id.
    pub account: String,
    pub value: String,
}

impl std::fmt::Debug for SecretEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretEntry")
            .field("service", &self.service)
            .field("account", &self.account)
            .field("value", &"<redacted>")
            .finish()
    }
}

/// The columns of a `hosts` row the SSH stack reads.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HostRecord {
    pub id: String,
    pub name: String,
    pub host_address: String,
    pub port: i64,
    pub username: String,
    pub auth_method: String,
    pub private_key_path: Option<String>,
    pub keep_alive_interval: Option<i64>,
    pub keep_alive_tries: Option<i64>,
    pub default_path_ssh: Option<String>,
    pub credential_id: Option<String>,
    pub jump_host_id: Option<String>,
    /// JSON array of tunnel configs, as stored in the `tunnels` column.
    pub tunnels: Option<String>,
}

/// The columns of a `credentials` row the SSH stack reads.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CredentialRecord {
    pub id: String,
    pub name: String,
    pub cred_type: String,
    pub key_path: Option<String>,
    pub has_secret: bool,
}

/// Everything the daemon needs to resolve a host without the app's database
/// or secret store: the host row, its jump host, the referenced credentials
/// and the resolved secrets. Kept in RAM only (needed for keepalive and
/// reconnects by the transport).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SshHostSnapshot {
    pub hosts: Vec<HostRecord>,
    pub credentials: Vec<CredentialRecord>,
    pub secrets: Vec<SecretEntry>,
}

struct Redacted<'a>(&'a Option<String>);

impl std::fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(_) => f.write_str("Some(<redacted>)"),
            None => f.write_str("None"),
        }
    }
}

/// [`labonair_ssh::SshConnectRequest`] plus the metadata of the hosted
/// session that carries the PTY.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SshConnectParams {
    /// The app's SSH session id (tab id).
    pub session_id: String,
    pub host_id: String,
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub initial_cols: Option<u32>,
    pub initial_rows: Option<u32>,
    pub blocks: bool,
    pub connect_timeout_secs: Option<u64>,
    /// `None` = keepalive on with the daemon default (25 s, 3 misses).
    pub keepalive_interval_secs: Option<u64>,
    pub keepalive_max_failures: Option<u32>,
    /// One-off jump route replacing the stored chain; see
    /// [`labonair_ssh::SshConnectRequest::route_override`].
    pub route_override: Option<Vec<String>>,
    /// Host rows and secrets for this connect; see [`SshHostSnapshot`].
    pub host: SshHostSnapshot,
    /// Wire id of the hosted session; allocated by the daemon when `None`.
    pub id: Option<SessionId>,
    pub pane_tag: Option<String>,
    pub label: Option<String>,
    /// Daemon-side scrollback lines for the shadow emulator.
    pub scrollback: Option<u32>,
    pub persist_key: Option<String>,
    /// Palette for the shadow emulator; xterm defaults when `None`.
    pub colors: Option<WireColors>,
    /// The app's `SSH_AUTH_SOCK` at connect time; the daemon authenticates
    /// with this agent instead of its own environment (ADR 0006). `None` =
    /// fall back to the daemon's environment (older clients).
    pub auth_sock: Option<String>,
}

impl std::fmt::Debug for SshConnectParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshConnectParams")
            .field("session_id", &self.session_id)
            .field("host_id", &self.host_id)
            .field("password", &Redacted(&self.password))
            .field("passphrase", &Redacted(&self.passphrase))
            .field("initial_cols", &self.initial_cols)
            .field("initial_rows", &self.initial_rows)
            .field("blocks", &self.blocks)
            .field("connect_timeout_secs", &self.connect_timeout_secs)
            .field("keepalive_interval_secs", &self.keepalive_interval_secs)
            .field("keepalive_max_failures", &self.keepalive_max_failures)
            .field("route_override", &self.route_override)
            .field("host", &self.host)
            .field("id", &self.id)
            .field("pane_tag", &self.pane_tag)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Mirror of `labonair_transfers::TransferResolution`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireResolution {
    Overwrite,
    Skip,
    SkipAll,
    Rename { name: String },
    Abort,
}

impl From<labonair_transfers::TransferResolution> for WireResolution {
    fn from(resolution: labonair_transfers::TransferResolution) -> Self {
        use labonair_transfers::TransferResolution as R;
        match resolution {
            R::Overwrite => Self::Overwrite,
            R::Skip => Self::Skip,
            R::SkipAll => Self::SkipAll,
            R::Rename(name) => Self::Rename { name },
            R::Abort => Self::Abort,
        }
    }
}

impl From<WireResolution> for labonair_transfers::TransferResolution {
    fn from(resolution: WireResolution) -> Self {
        use labonair_transfers::TransferResolution as R;
        match resolution {
            WireResolution::Overwrite => R::Overwrite,
            WireResolution::Skip => R::Skip,
            WireResolution::SkipAll => R::SkipAll,
            WireResolution::Rename { name } => R::Rename(name),
            WireResolution::Abort => R::Abort,
        }
    }
}

/// Transfer worker settings (`labonair_transfers::TransferSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferConfig {
    pub max_concurrent: usize,
    pub chunk_size: usize,
    /// `ask` | `overwrite` | `skip`. While no UI client is connected the
    /// daemon treats `overwrite` as `ask`: it never overwrites unattended.
    pub default_conflict_resolution: String,
    /// `ask` | `skip` | `abort`.
    pub on_folder_file_error: String,
}

/// One transfer job with its log and pending prompt, as the daemon's
/// `TransferRegistry` knows it (`labonair_transfers::TransferSnapshot`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireTransferSnapshot {
    pub job: labonair_transfers::TransferJob,
    /// `(timestamp_ms, message)`.
    pub steps: Vec<(i64, String)>,
    /// `(source_path, destination_path)` of a pending conflict.
    pub conflict: Option<(String, String)>,
    /// `(path, error)` of a pending per-file error.
    pub file_error: Option<(String, String)>,
}

/// A hosted SSH session as listed by [`RpcCall::ListSshSessions`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SshSessionInfo {
    /// Wire id for `Attach`/`Detach`/`Kill`/`Ack`/`Resize` and data frames.
    pub session: SessionId,
    pub ssh_session_id: String,
    pub host_id: String,
    /// `false` while connecting or after the connection was lost.
    pub connected: bool,
    pub lost_reason: Option<String>,
    pub pane_tag: Option<String>,
    pub label: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

/// A request/response call; see [`Message::Rpc`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "rare RPC calls; boxing would only make the client API clumsy"
)]
pub enum RpcCall {
    /// Start receiving [`Message::BusEvent`]s. The daemon first replays its
    /// current state as events (per live SSH session `session_established`
    /// or `ssh_connection_lost`; per transfer job `transfer_progress`,
    /// `transfer_step`s and a pending `file_conflict` / `file_error`, oldest
    /// job first), then answers `RpcOk(Unit)`, then streams live events.
    /// Completed jobs are dropped from the daemon after they were replayed.
    /// Without a subscribed connection host-key prompts fail closed.
    SubscribeEvents,
    UnsubscribeEvents,

    // SshConnectionService
    /// `connect`: creates a hosted SSH session. The reply carries its wire
    /// id; `Attach` it to receive the snapshot and live output (PTY bytes
    /// never travel in the reply). Output arriving before the attach is part
    /// of the snapshot.
    SshConnect(SshConnectParams),
    SshDisconnect {
        session_id: String,
    },
    /// Answer to a `known_hosts_warning` event.
    SshTrustHost {
        session_id: String,
        #[serde(default)]
        prompt_request_id: Option<labonair_ssh::PromptRequestId>,
        accepted: bool,
    },

    /// Answer to a `hop_prompt` event (v3). `answer` never prints a secret in
    /// `Debug`.
    SshAnswerPrompt {
        session_id: String,
        prompt_request_id: labonair_ssh::PromptRequestId,
        answer: labonair_ssh::PromptAnswer,
    },

    // SshForwardService (v3). Mutating calls carry the host snapshot (chain +
    // secrets, RAM only) like `SshConnect`.
    SshForwardOpen {
        request: labonair_ssh::ForwardOpenRequest,
        host: SshHostSnapshot,
    },
    SshForwardClose {
        id: labonair_ssh::ForwardId,
    },
    SshForwardRestart {
        id: labonair_ssh::ForwardId,
    },
    SshForwardAnswerPrompt {
        id: labonair_ssh::ForwardId,
        prompt_request_id: labonair_ssh::PromptRequestId,
        answer: labonair_ssh::PromptAnswer,
    },
    SshForwardAttachHost {
        host_id: String,
        host: SshHostSnapshot,
    },
    SshForwardDetachHost {
        host_id: String,
    },
    SshForwardList,
    /// Auto-reconnect policy of the daemon's forward engine (fire-and-forget).
    SshForwardSetPolicy {
        auto_reconnect: bool,
    },

    // SshPtyService (the hot path is `DataKind::SequencedInput` / `Message::Resize` on
    // the wire id; these are the by-ssh-id equivalents)
    SshPtyWrite {
        session_id: String,
        data: String,
    },
    SshPtyResize {
        session_id: String,
        cols: u32,
        rows: u32,
    },

    /// One-shot command on an existing session (`SshExecService`): what remote
    /// git and snippet runs need from the session map the app
    /// cannot see. `stdin` is base64; written first, then EOF.
    SshExec {
        session_id: String,
        command: String,
        #[serde(default)]
        stdin: Option<String>,
    },

    // SshRemoteCommandService
    SshChown {
        session_id: String,
        path: String,
        owner: String,
        group: String,
    },
    SshCalculateSize {
        session_id: String,
        path: String,
    },
    SshCopy {
        session_id: String,
        from: String,
        to: String,
    },

    // SshRemoteFileService (local paths are on the daemon's machine, i.e.
    // the app's: same user, same filesystem)
    SshPrepareRemoteEdit {
        session_id: String,
        remote_path: String,
        max_bytes: Option<u64>,
    },
    SshSaveRemoteEdit {
        session_id: String,
        remote_path: String,
        local_temp_path: String,
        overwrite_changed: bool,
    },
    SshCleanupRemoteEditTemp {
        local_temp_path: String,
    },

    // SftpSessionService / SftpBrowserService (`session` is the handle string)
    SftpOpen {
        ssh_session: String,
    },
    SftpClose {
        session: String,
    },
    SftpReadDir {
        session: String,
        path: String,
    },
    SftpRename {
        session: String,
        old_path: String,
        new_path: String,
    },
    SftpDelete {
        session: String,
        paths: Vec<String>,
    },
    SftpMkdir {
        session: String,
        path: String,
        recursive: bool,
    },
    SftpCreateFile {
        session: String,
        path: String,
    },
    SftpChmod {
        session: String,
        path: String,
        mode: u32,
    },

    // TransferService
    /// Local paths must be absolute (or `~`-prefixed); relative and empty
    /// paths are rejected.
    TransferEnqueue {
        session_id: String,
        host_id: String,
        src_path: String,
        dest_path: String,
        direction: labonair_transfers::TransferDirection,
    },
    TransferCancel {
        job_id: String,
    },
    TransferResolve {
        job_id: String,
        resolution: WireResolution,
        #[serde(default)]
        prompt_request_id: Option<labonair_transfers::TransferPromptId>,
    },
    /// Claim a parked decision after its current owner disconnected.
    TransferRecoverConflict {
        job_id: String,
    },
    TransferConfigure(TransferConfig),
    ListTransfers,
    ListSshSessions,

    /// A call from a newer peer; answered with an error.
    #[serde(other)]
    Unknown,
}

/// Successful result of an [`RpcCall`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RpcValue {
    Unit,
    Text(String),
    /// Reply to `SshConnect`: wire id of the hosted session.
    SshConnected {
        session: SessionId,
    },
    /// Reply to `SftpOpen`: the handle string.
    SftpHandle(String),
    Entries(Vec<labonair_sftp::RemoteEntry>),
    /// Reply to `SshSaveRemoteEdit`.
    RemoteSave(labonair_ssh::SshRemoteSave),
    /// Reply to `TransferEnqueue`.
    JobId(String),
    Transfers(Vec<WireTransferSnapshot>),
    SshSessions(Vec<SshSessionInfo>),
    /// Reply to `SshForwardList` (origin is always `Daemon`).
    Forwards(Vec<labonair_ssh::ForwardInfo>),
    /// Reply to `SshExec`; `stdout` / `stderr` are base64.
    Exec {
        stdout: String,
        stderr: String,
        exit_code: i32,
    },
}

/// A failed [`RpcCall`]. `code` is the `LabonairError` variant name when the
/// service returned a typed error (`AuthFailed`, `NetworkError`,
/// `HostKeyMismatch`, `IoError`, `Internal`, `NotConnected`, `NotFound`,
/// `PermissionDenied`, `InvalidInput`, `Timeout`, `Conflict`), `None` for the
/// services that return a plain string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireError {
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
}

impl WireError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }

    pub fn from_labonair(error: &labonair_errors::LabonairError) -> Self {
        let value = serde_json::to_value(error).unwrap_or_default();
        Self {
            code: value
                .get("code")
                .and_then(|c| c.as_str())
                .map(str::to_string),
            message: value
                .get("message")
                .and_then(|m| m.as_str())
                .map_or_else(|| error.to_string(), str::to_string),
        }
    }

    /// Rebuild the typed error. Unknown or missing codes become `Internal`.
    pub fn into_labonair(self) -> labonair_errors::LabonairError {
        use labonair_errors::LabonairError as E;
        let m = self.message;
        match self.code.as_deref() {
            Some("AuthFailed") => E::AuthFailed(m),
            Some("NetworkError") => E::NetworkError(m),
            Some("HostKeyMismatch") => E::HostKeyMismatch(m),
            Some("IoError") => E::IoError(m),
            Some("NotConnected") => E::NotConnected(m),
            Some("NotFound") => E::NotFound(m),
            Some("PermissionDenied") => E::PermissionDenied(m),
            Some("InvalidInput") => E::InvalidInput(m),
            Some("Timeout") => E::Timeout(m),
            Some("Conflict") => E::Conflict(m),
            _ => E::Internal(m),
        }
    }
}

impl From<String> for WireError {
    fn from(message: String) -> Self {
        Self::plain(message)
    }
}

impl From<labonair_errors::LabonairError> for WireError {
    fn from(error: labonair_errors::LabonairError) -> Self {
        Self::from_labonair(&error)
    }
}
