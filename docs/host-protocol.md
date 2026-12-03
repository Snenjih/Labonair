# Detached host wire protocol

Reference for the protocol between the app and the detached session host
(`labonair-host`). Source of truth: `crates/terminal-host/src/protocol.rs`.
Design rationale lives in the ADRs: [0009](adr/0009-detached-session-host.md),
[0010](adr/0010-shared-workspaces-and-multi-client-detached-sessions.md),
[0016](adr/0016-multi-hop-jump-routes-and-port-forwards.md),
[0023](adr/0023-protocol-v4-typed-errors-and-list-ids.md),
[0024](adr/0024-per-session-scrollback-and-per-connection-auth-sock.md),
[0025](adr/0025-async-host-control-contract.md),
[0031](adr/0031-terminal-program-notifications.md),
[0035](adr/0035-public-automation-event-catalog.md).

## 1. Framing

A connection is a stream of frames; integers are little-endian.

| Frame | Layout | Use |
|---|---|---|
| Data | `kind:u8 \| session:u64 \| len:u32 \| bytes` | Hot path, no serialization |
| Control | `0x80 \| len:u32 \| JSON` | One `Message` (`{"type": "<snake_case>", ...}`) |

`MAX_FRAME_LEN` = 32 MiB; a larger announced payload is `ProtocolError::Oversize`.
An unknown frame type byte is `ProtocolError::UnknownFrameType`.

`DataKind`:

| Kind | Byte | Direction | Meaning |
|---|---|---|---|
| `Output` | 0x01 | daemon to client | Live PTY output |
| `Input` | 0x02 | client to daemon | Legacy (v1) unsequenced input; also the SSH-by-wire-id hot path |
| `Snapshot` | 0x03 | daemon to client | Emulator state as escape sequences, sent right after `Attached` |
| `Resync` | 0x04 | daemon to client | Client fell behind and output was dropped: reset emulator, feed snapshot, continue with `Output` |
| `SequencedInput` | 0x05 | client to daemon | v2 input: 16-byte attachment id + little-endian u64 sequence number + bytes; acknowledged by `InputAck` / `InputRejected` |

New frame kinds require a `proto_version` bump.

## 2. Versions and compatibility

| Constant | Value | Meaning |
|---|---|---|
| `PROTO_VERSION` | 4 | Version this build speaks |
| `MIN_COMPAT` | 1 | Oldest peer version the build understands (the daemon keeps v1 clients working) |
| `CLIENT_MIN_COMPAT` | 2 | Floor the app requires (`Hello::current` sends it as `min_compat`) |
| `FORWARDS_PROTO` | 3 | First version carrying port forwards |
| `MAX_SCROLLBACK_LINES` | 200 000 | Per-session scrollback cap (ADR 0024) |

History:

- v1: ADR 0009. Single attached client, `Input` frames, `DetachReason::Stolen`.
- v2: ADR 0010. Multiple attachments (`TerminalAttachmentId`), `SequencedInput`,
  `InputAck`/`InputRejected`, `AttachmentState`, resize-controller lease
  (`RequestResizeControl`).
- v3: ADR 0016. Jump-hop prompts (`hop_prompt` bus event, `SshAnswerPrompt`)
  and port-forward RPCs (`SshForward*`, `Forwards`, `FORWARD_*` bus events).
- v4: ADR 0023. `ErrorKind` on `Error`; `req_id` on `ListSessions`/`Sessions`.
- ADR 0024: additive fields only (`Hello.scrollback_lines`, `CreateOptions`
  scrollback, per-connection auth sock); no version bump.
- ADR 0031: additive `TerminalNotification` message and
  `HelloAck.terminal_notifications`; no version bump. With several
  attachments only the resize-lease holder notifies. Without the capability
  that client parses the live byte stream itself. Snapshots never notify;
  notifications of unattached sessions are dropped.
- ADR 0035: the existing `SessionEvent` values for title, cwd, command
  boundaries, and bell, plus `TerminalNotification`, are adapted by the app
  to the public automation vocabulary. No protocol addition or version bump
  was needed; both local and hosted sessions feed the same terminal emulator
  event adapter. Automation events are emitted only for the attached pane and
  never contain command text or clipboard data.
- ADRs 0043/0044: local PTYs set an OSC 7577 token inside the PTY owner. Accepted
  reports and authenticated rejection outcomes travel only in the dedicated
  `ProgramResumeUpdate` control message to the local app. `ListProgramResumeReports`
  is request-scoped to one local session and `ClearProgramResumeReport` removes
  one owner record. Resume arguments are never placed in `SessionEvent`,
  `BusEvent`, or automation payloads; the token never crosses the host protocol.

Rules:

- Additive evolution: new fields use `#[serde(default)]` (optional ones also
  `skip_serializing_if`); new messages are new variants. Unknown `Message` /
  `RpcCall` types decode to `Unknown` (`#[serde(other)]`) and are ignored
  (calls are answered with an error).
- `HelloAck.compatible` is true when both sides accept each other's version.
  When false the daemon serves only `ListSessions`, `Kill` and `Shutdown`, so
  the app can offer "Restart host (N sessions end)".
- v4 app with v2/v3 daemon: compatible. Errors arrive with `kind` absent
  (`Unknown`); `Sessions` has no `req_id`; forwards RPCs are unavailable on v2
  (check `FORWARDS_PROTO`).
- v4 app with v1 daemon: incompatible (below `CLIENT_MIN_COMPAT`).
- v1 peer to a v4 daemon: served on the legacy path (`Input`, no attachments);
  v1/v2/v3 peers never see the v4 additions.

## 3. Messages

`Message` (`#[non_exhaustive]`, tag `type`).

| Group | Variant | Direction | Notes |
|---|---|---|---|
| Handshake | `Hello` | c to d | First frame; `proto_version`, `min_compat`, `build_id`, `scrollback_lines` |
| | `HelloAck` | d to c | `proto_version`, `min_compat`, `build_id`, `pid`, `compatible`, `session_count`, `terminal_notifications` |
| Session control | `CreateSession` | c to d | `req_id`, optional `id`, `options`, `colors`; creator is not attached |
| | `Created` | d to c | `req_id`, `session` |
| | `Attach` | c to d | `cols`, `rows`, optional `attachment_id` |
| | `Attached` | d to c | Adds `attached_count`, `resize_controller`, `acknowledged_input_sequence` |
| | `Detach` / `Detached` | c to d / d to c | `Detached` carries `DetachReason` |
| | `Resize` | c to d | Requires the resize lease on v2 |
| | `RequestResizeControl` | c to d | Claim the lease |
| | `Kill` | c to d | End and forget the session |
| | `Ack` | c to d | Forget an exited session |
| | `ListSessions` | c to d | v4: optional `req_id` |
| | `Sessions` | d to c | Echoes `req_id` |
| | `Shutdown` | c to d | Kill all sessions, stop the daemon |
| Output and events | `AttachmentState` | d to c | Attached count or resize controller changed |
| | `InputAck` / `InputRejected` | d to c | Cumulative sequence ack / rejection with `reason` |
| | `Event` | d to c | `SessionEvent` (see below) |
| | `ProgramResumeUpdate` | d to c | Private accepted report or rejection from OSC 7577; not a public event or bus payload (ADR 0043) |
| | `ListProgramResumeReports` | c to d | Request sensitive reports for one local PTY |
| | `ProgramResumeReports` | d to c | `req_id`, report list; request-scoped response |
| | `ClearProgramResumeReport` | c to d | Remove one `owner_pid` record for a local PTY |
| | `ProgramResumeCleared` | d to c | `req_id` acknowledgement |
| | `TerminalNotification` | d to c | `session`, `title?`, `body`; OSC 9/777, sent only to the resize-lease holder; announced by `HelloAck.terminal_notifications` (ADR 0031) |
| | `SessionExited` | d to c | `exit_code`; session stays `Exited` until `Ack` |
| | `ConnectionLost` | d to c | Hosted SSH connection dropped; `reason` |
| Errors | `Error` | d to c | `req_id`, `session`, `kind: ErrorKind`, `message` |
| RPC | `Rpc` | c to d | `req_id`, `call: RpcCall`; may be answered out of order |
| | `RpcOk` | d to c | `value: RpcValue` |
| | `RpcErr` | d to c | `error: WireError { code, message }` |
| Bus | `BusEvent` | d to c | `name`, JSON `payload`; only after `SubscribeEvents` |
| Forward compat | `Unknown` | any | Message from a newer peer; ignore |

Supporting enums:

- `ErrorKind` (snake_case): `Unknown` (default; every error from a v<4 daemon),
  `Gone` (session unknown, it is gone), `Rejected` (refused, session is fine).
- `SessionStatus`: `Running`, `Exited`.
- `SessionEvent`: `Title`, `Cwd`, `PromptStart`, `PromptEnd`, `CommandStart`,
  `CommandFinished`, `Bell`.
- `DetachReason`: `Stolen` (legacy v1), `Shutdown`, `Overflow` (reserved).

## 4. SSH, SFTP and transfer RPC

`RpcCall` (tag `call`), answered by `RpcOk` or `RpcErr` with the same `req_id`.

| Area | Calls |
|---|---|
| Events | `SubscribeEvents`, `UnsubscribeEvents` |
| SSH connection | `SshConnect`, `SshDisconnect`, `SshTrustHost`, `SshAnswerPrompt` |
| Forwards (v3) | `SshForwardOpen`, `SshForwardClose`, `SshForwardRestart`, `SshForwardAnswerPrompt`, `SshForwardAttachHost`, `SshForwardDetachHost`, `SshForwardList`, `SshForwardSetPolicy` |
| SSH PTY and exec | `SshPtyWrite`, `SshPtyResize`, `SshExec`, `SshChown`, `SshCalculateSize`, `SshPrepareRemoteEdit`, `SshSaveRemoteEdit`, `SshCleanupRemoteEditTemp` |
| SFTP | `SftpOpen`, `SftpClose`, `SftpReadDir`, `SftpRename`, `SftpDelete`, `SftpMkdir`, `SftpCreateFile`, `SftpChmod` |
| Transfers | `TransferEnqueue`, `TransferCancel`, `TransferResolve`, `TransferRecoverConflict`, `TransferConfigure`, `ListTransfers` |
| Listing | `ListSshSessions` |
| Forward compat | `Unknown` |

`RpcValue` (tag `kind`, content `data`): `Unit`, `Text`, `SshConnected`,
`SftpHandle`, `Entries`, `JobId`, `Transfers`, `SshSessions`, `Forwards`,
`Exec` (stdout/stderr base64). `WireError.code` is the `LabonairError` variant
name or `None`.

Bus events (`BusEvent.name`): `ssh_connect_log`, `known_hosts_warning`,
`hop_prompt`, `auth_required`, `passphrase_required`, `session_established`,
`ssh_connection_lost`, `sftp_ready`, `transfer_progress`, `transfer_step`,
`file_conflict`, `file_error`, plus the forward events:

| Constant | Name | Payload |
|---|---|---|
| `FORWARD_RESET` | `forward_reset` | `null`; a full forward replay starts, drop cached forwards |
| `FORWARD_CHANGED` | `forward_changed` | `ForwardInfo` (origin `Daemon`) |
| `FORWARD_REMOVED` | `forward_removed` | `{ "id": "<forward id>" }` |

On `SubscribeEvents` the daemon first replays current state as events, then
answers `RpcOk(Unit)`, then streams live. Without a subscribed connection,
host-key prompts fail closed.
