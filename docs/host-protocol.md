# Session host wire protocol

Reference for the protocol between the app and the session host
(`labonair-host`). Source of truth: `crates/terminal-host/src/protocol.rs`.
Design rationale lives in the ADRs: [0006](adr/0006-session-host.md),
[0009](adr/0009-jump-routes-and-port-forwards.md),
,
[0011](adr/0011-automation-control.md),
[0006](adr/0006-session-host.md),
[0007](adr/0007-server-authoritative-workspace.md),
[0008](adr/0008-session-lifecycle-and-restore.md),
[0006](adr/0006-session-host.md).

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
| `Snapshot` | 0x03 | daemon to client | Emulator state as escape sequences, including Kitty image bytes and visible placements, sent right after `Attached` |
| `Resync` | 0x04 | daemon to client | Client fell behind and output was dropped: reset emulator, feed snapshot, continue with `Output` |
| `SequencedInput` | 0x05 | client to daemon | Input (including hosted SSH sessions): 16-byte attachment id + little-endian u64 sequence number + bytes; acknowledged by `InputAck` / `InputRejected` |

New frame kinds raise `API_REVISION`.

Kitty graphics in snapshots support direct PNG, RGB and RGBA data, chunked transfers, identified placements and deletion. The terminal does not open paths or shared-memory names from Kitty commands. Image storage is capped at 8 MiB per session so replay data stays bounded for the host frame limit.

## 2. API revision and compatibility

| Constant | Value | Meaning |
|---|---|---|
| `API_REVISION` | 20 | Revision this build speaks. Equal revisions are compatible, any other pair is not (ADR 0006) |
| `MAX_SCROLLBACK_LINES` | 200 000 | Per-session scrollback cap (ADR 0006) |

Raise `API_REVISION` for every change of a message, a wire type or its meaning. `scripts/lint-repo.py` (rule R24) compares a hash of `protocol.rs`, `resume_protocol.rs`, `tree_intent.rs` and the wire types of `labonair-workspace-storage`, `labonair-ssh` and `labonair-transfers` with `crates/terminal-host/api-revision.lock`; after a reviewed change run `python3 -I scripts/lint-repo.py --update-api-lock` (it refuses while `API_REVISION` is unchanged; `--no-wire-change` records that the edit touched no message, wire type or meaning). `Hello` and `HelloAck` stay readable by every revision: all their fields are optional on the wire.

Message groups (only the current revision is served, [ADR 0006](adr/0006-session-host.md)):

- Attachments and input: `TerminalAttachmentId`, `SequencedInput`, `InputAck`/`InputRejected`, `AttachmentState`, resize-controller lease `RequestResizeControl` ([ADR 0006](adr/0006-session-host.md)).
- SSH: jump-hop prompts (`hop_prompt` bus event, `SshAnswerPrompt`) and port-forward RPCs (`SshForward*`, `Forwards`, `FORWARD_*` bus events) ([ADR 0009](adr/0009-jump-routes-and-port-forwards.md)).
- Errors: `ErrorKind` on `Error`; `req_id` on `ListSessions`/`Sessions`.
- Workspace Space messages; leases are connection-bound ([ADR 0007](adr/0007-server-authoritative-workspace.md)): `WorkspaceTreeIntent`, atomic `WorkspaceMoveTab`, `WorkspaceScrollbackRefs` / `WorkspaceScrollbackKeys`, `WorkspaceReadSpace`, `WorkspaceDeleteSpace`, `WorkspaceSpacesChanged`; `SpaceSummary.revision`; `ErrorKind::WorkspaceSpaceOccupied`.
- `SessionInfo.restored`: the host recreated the session from its snapshot after a restart ([ADR 0008](adr/0008-session-lifecycle-and-restore.md)).
- `Hello.tied_to_app` (default `false`): the client wants the host to exit with the last client. `Hello.scrollback_lines`, `CreateOptions` and `SshConnectParams` scrollback are clamped to `1..=MAX_SCROLLBACK_LINES`; `SshConnectParams.auth_sock` carries the app's agent socket.
- `TerminalNotification` and `HelloAck.terminal_notifications`. With several attachments only the resize-lease holder notifies. Snapshots never notify; notifications of unattached sessions are dropped.
- Automation ([ADR 0011](adr/0011-automation-control.md)): the app adapts `SessionEvent` values for title, cwd, command boundaries and bell, plus `TerminalNotification`, to the public automation vocabulary. Local and hosted sessions feed the same terminal emulator event adapter; events are emitted only for the attached pane and never contain command text or clipboard data.
- Program resume ([ADR 0013](adr/0013-program-resume-reports.md)): local PTYs set an OSC 7577 token inside the PTY owner. Accepted reports and authenticated rejection outcomes travel only in the `ProgramResumeUpdate` control message to the local app. `ListProgramResumeReports` is request-scoped to one local session and `ClearProgramResumeReport` removes one owner record. Resume arguments are never placed in `SessionEvent`, `BusEvent` or automation payloads; the token never crosses the host protocol.
- `HelloAck.started_at`, `HelloAck.helper_hash` and `ShutdownIfIdle` ([ADR 0006](adr/0006-session-host.md)).
- Link liveness ([ADR 0006](adr/0006-session-host.md)): `Ping` is answered by `Pong` (also by a host that is incompatible); `Stopping` is pushed to every client before a requested stop (`Shutdown`, `ShutdownIfIdle`) closes the connections.

### Server lifetime and status

The host records, per connection that sent a `Hello`, whether it set `tied_to_app`. When a connection ends, the host exits with `ExitReason::AppClosed` if that connection was the last client and had asked for it: sessions are killed; with `sessionRestore` on (latest claim) the snapshot and scrollbacks are kept like on `Signal`, otherwise the snapshot is removed (ADR 0008). Any other last client (a `detached` server) leaves the host running under its idle timeout; connections that never sent a `Hello` (reachability probes) do not count. The app sends `tied_to_app` from `general.serverLifetime = tiedToApp`, fixed when it first connects.

`labonair-host status [--data-dir PATH]` (default data dir `<local data dir>/Labonair`) connects through the normal handshake plus `ListSessions` and never starts a host. It prints `running` followed by `version`, `api_revision`, `pid`, `started_at` (Unix ms), `helper_hash`, `sessions` and `compatible`, and exits 0; with no host it prints `not running` and exits 1. Settings › Sessions & Host shows the versions, uptime, compatibility and sessions of the same host.

### Developing the host

`cargo run -p labonair` builds only the `labonair` binary. Use
`scripts/dev.sh`, which builds `labonair-host` and `labonair-cli` first and then
runs the app; the session server is required (ADR 0007). The app
then replaces a running host of another build that holds nothing, silently; a
busy one is kept until it is restarted.

Rules:

- Additive evolution: new fields use `#[serde(default)]` (optional ones also
  `skip_serializing_if`); new messages are new variants. Unknown `Message` /
  `RpcCall` types decode to `Unknown` (`#[serde(other)]`) and are ignored
  (calls are answered with an error).
- `HelloAck.compatible` is true when both revisions are equal.
  When false the daemon serves only `ListSessions`, `Kill`, `Shutdown` and `ShutdownIfIdle`, so
  the app can offer "Restart host (N sessions end)".
- Peers of any other revision are incompatible; there is no per-revision path
  ([ADR 0006](adr/0006-session-host.md)). The client compares
  `HelloAck.revision` with its own and reports a `SkewDirection`:
  `HostOlder` (the daemon may be restarted or, when idle and stale, replaced;
  restarting ends its sessions) or `AppOlder` (the daemon belongs to a newer
  app: no restart, stop or automatic replacement is offered or performed, the
  text is "This app is older than the running Labonair server. Update
  Labonair."). `labonair-host status` prints `compatible: no (host older)` or
  `no (app older)`.

## 3. Messages

`Message` (`#[non_exhaustive]`, tag `type`).

| Group | Variant | Direction | Notes |
|---|---|---|---|
| Handshake | `Hello` | c to d | First frame; `revision`, `build_id`, `scrollback_lines`, `tied_to_app` |
| | `HelloAck` | d to c | `revision`, `build_id`, `pid`, `compatible`, `session_count`, `terminal_notifications`, `started_at` (Unix ms), `helper_hash` |
| Session control | `CreateSession` | c to d | `req_id`, optional `id`, `options`, `colors`; creator is not attached |
| | `Created` | d to c | `req_id`, `session` |
| | `Attach` | c to d | `cols`, `rows`, `attachment_id` |
| | `Attached` | d to c | Adds `attached_count`, `resize_controller`, `acknowledged_input_sequence` |
| | `Detach` / `Detached` | c to d / d to c | One attachment ends; the session lives on. `Detached` carries `DetachReason` |
| | `Resize` | c to d | Requires the resize lease |
| | `RequestResizeControl` | c to d | Claim the lease |
| | `Kill` | c to d | End and forget the session |
| | `Ack` | c to d | Forget an exited session |
| | `ListSessions` | c to d | Optional `req_id`; a timed-out call removes its own waiter |
| | `Sessions` | d to c | Echoes `req_id`; each `SessionInfo` carries `pane_tag` (the restore key) and `restored` |
| | `Shutdown` | c to d | Kill all sessions, stop the daemon |
| | `ShutdownIfIdle` | c to d | Stop only without sessions, SSH/SFTP connections, transfers and forwards (ADR 0006) |
| Output and events | `AttachmentState` | d to c | Attached count or resize controller changed |
| | `InputAck` / `InputRejected` | d to c | Cumulative sequence ack / rejection with `reason` |
| | `Event` | d to c | `SessionEvent` (see below) |
| | `ProgramResumeUpdate` | d to c | Private accepted report or rejection from OSC 7577; not a public event or bus payload (ADR 0013) |
| | `ListProgramResumeReports` | c to d | Request sensitive reports for one local PTY |
| | `ProgramResumeReports` | d to c | `req_id`, report list; request-scoped response |
| | `ClearProgramResumeReport` | c to d | Remove one `owner_pid` record for a local PTY |
| | `ProgramResumeCleared` | d to c | `req_id` acknowledgement |
| | `TerminalNotification` | d to c | `session`, `title?`, `body`; OSC 9/777, sent only to the resize-lease holder; announced by `HelloAck.terminal_notifications` |
| | `SessionExited` | d to c | `exit_code`; session stays `Exited` until `Ack` |
| | `ConnectionLost` | d to c | Hosted SSH connection dropped; `reason` |
| Workspace | `WorkspaceClaim` | c to d | `req_id`, `instance_id`, `restore`; claims the startup Space |
| | `WorkspaceJoin` | c to d | `req_id`, `space_id`; moves the held lease to that Space (also an occupied one) |
| | `WorkspaceCreateSpace` | c to d | `req_id`; creates an empty Space and moves the held lease to it |
| | `WorkspaceListSpaces` | c to d | `req_id` |
| | `WorkspaceReorderSpace` | c to d | `req_id`, `space_id`, zero-based `position`; requires any held Workspace lease. The host persists and compacts catalog display positions, independently of last-used recency, then answers with `WorkspaceSpaces` and broadcasts the ordered catalog |
| | `WorkspaceReadSpace` | c to d | `req_id`, `space_id`; answered by `WorkspaceClaimed` with `generation` 0 (no lease is granted). Needs no lease; the Space's revision, participants and recency stay unchanged |
| | `WorkspaceDeleteSpace` | c to d | `req_id`, `space_id`; the connection must hold a lease (any Space). Deletes the Space whoever holds it, this connection included, answered by `WorkspaceLeft` (`deleted`). Every holder loses its lease; the catalog push reaches them before their lease entries are dropped. Unknown Space: `WorkspaceSpaceNotFound`; no lease: `WorkspaceLeaseLost` |
| | `WorkspaceApply` | c to d | `req_id`, `space_id`, `expected_revision`, `change`; requires the lease on `space_id` |
| | `WorkspaceMoveTab` | c to d | `req_id`, `source_space`, `expected_source_revision`, `destination_space`, `tab_id`, `position`; requires the source lease. The host atomically removes the tab from the source and adds it to the destination; the destination may be occupied. It clamps the position to keep pinned tabs before unpinned tabs |
| | `WorkspaceTreeIntent` | c to d | `req_id`, `space_id`, `tab_id`, `expected_revision`, `intent`; requires the lease. Host applies the intent to the tab payload (a `PaneGroupSnapshot`), commits `UpdateTab` (or `RemoveTab`), answers `WorkspaceApplied`, and pushes `WorkspaceChanged` like `WorkspaceApply`. Unknown tab, malformed payload or invalid intent: `Rejected` with the reason; stale revision / lost lease use the usual workspace errors |
| | `WorkspaceLeave` | c to d | `req_id`; leaves the held Space, deleting it if empty. The daemon accepts it; the host client never sends it (the app ends a lease by closing the connection and removes Spaces with `WorkspaceDeleteSpace`) |
| | `WorkspaceScrollbackRefs` | c to d | `req_id`, `except?` (`[space_id, tab_id]`); answered by `WorkspaceScrollbackKeys`; no lease needed |
| | `WorkspaceClaimed` | d to c | Answers claim/join/create: `req_id`, `space`, `generation` |
| | `WorkspaceSpaces` | d to c | `req_id`, `spaces` |
| | `WorkspaceApplied` | d to c | `req_id`, `committed` |
| | `WorkspaceMovedTab` | d to c | `req_id`, `source`, `destination`; confirms the two atomic change-log entries |
| | `WorkspaceLeft` | d to c | `req_id`, `outcome` (`left` / `deleted`) |
| | `WorkspaceScrollbackKeys` | d to c | `req_id`, `keys`: distinct scrollback keys referenced by the stored tabs of every Space, without the `except` tab |
| | `WorkspaceChanged` | d to c | Push `space_id`, `batch` to every connection holding that Space's lease (author included) after a successful apply |
| | `WorkspaceSpacesChanged` | d to c | Push `spaces` (complete `SpaceSummary` list, with `revision`) to every connection holding a lease, whenever the catalog differs from the last push: create, delete, rename, tab changes, and participants joining, leaving or disconnecting. Connections without a lease get none (use `WorkspaceListSpaces`) |
| Errors | `Error` | d to c | `req_id`, `session`, `kind: ErrorKind`, `message` |
| RPC | `Rpc` | c to d | `req_id`, `call: RpcCall`; may be answered out of order |
| | `RpcOk` | d to c | `value: RpcValue` |
| | `RpcErr` | d to c | `error: WireError { code, message }` |
| Bus | `BusEvent` | d to c | `name`, JSON `payload`; only after `SubscribeEvents` |
| Liveness | `Ping` / `Pong` | c to d / d to c | Probe and answer |
| | `Stopping` | d to c | A requested stop is under way; the closing connection is no crash |
| Forward compat | `Unknown` | any | Message from a newer peer; ignore |

Supporting enums:

- `ErrorKind` (snake_case): `Unknown` (default; omitted on the wire),
  `Gone` (session unknown, it is gone), `Rejected` (refused, session is fine),
  `WorkspaceConflict` (stale `expected_revision`), `WorkspaceLeaseLost` (no lease
  for the Space), `WorkspaceSpaceNotFound`, `WorkspaceSpaceOccupied` (joining a
  Space another connection holds without an explicit join).
- `SessionStatus`: `Running`, `Exited`.
- `SessionEvent`: `Title`, `Cwd`, `PromptStart`, `PromptEnd`, `CommandStart`,
  `CommandFinished`, `Bell`.
- `DetachReason`: `Shutdown`, `Overflow` (reserved).

Workspace Spaces are stored by the daemon in `<host dir>/workspace.db`
(`labonair-workspace-storage`). A lease is bound to the connection that claimed
it: the daemon never renews on a timer and releases the lease when the
connection closes (the Space and its tabs stay; the claim's `restore` flag
decides whether an unleased store is kept) or on `WorkspaceLeave` (accepted
by the daemon, not sent by the host client).

### The link owner and host control

`HostClient` publishes the `Link` (`Absent`, `Starting`, `Connected`, `Incompatible`, `Unresponsive`, `Failed`) and owns `ensure`, `observe`, `restart` and `stop` ([ADR 0006](adr/0006-session-host.md)). A host exists when `host.lock` is held (the holder writes its pid); a host that holds it but does not answer a handshake within 2 s is `Unresponsive`.

`labonair_terminal::HostControl` runs each control call on a dedicated thread with a hard timeout: `CALL_TIMEOUT` 3 s, `RESTART_TIMEOUT` 20 s; a hung host yields `Err` or `Unresponsive`. `list` on a missing host is an empty list, `status` reports `NotRunning`, `kill`/`ack`/`stop_all` on a missing host are errors ([ADR 0006](adr/0006-session-host.md)).

### Session snapshot and restore (ADR 0008)

The host keeps `<host dir>/sessions.json` (mode 0600, written atomically): `schema` (1), `restore` (the `sessionRestore` value of the latest `WorkspaceClaim`) and one entry per running local session that has a `pane_tag`: `key` (= `pane_tag`), `shell`, `args`, `cwd`, `cols`, `rows`, `label`, `blocks`, `scrollback_lines`. It never holds environment values, startup commands, scrollback or resume reports. A program launched through `/usr/bin/env` is stored as the login shell. The file is written about one second after a session is created, exits, is killed or acknowledged, changes its directory (OSC 7) or size, or the `restore` flag changes; synchronously on SIGTERM/SIGHUP (`ExitReason::Signal`, entries are kept). `Shutdown` and an idle exit delete it, and so does a tied-to-app exit when the claimed `restore` flag is `false`; with it `true` a tied-to-app exit keeps it (ADR 0008). A file with a larger `schema` is ignored and never overwritten or deleted by that host.

At startup, with `restore` true, the host recreates one shell per entry: same `pane_tag` and `persist_key` (the key), saved size, label, shell and arguments (login shell if missing), saved directory (`$HOME` if gone), the persisted scrollback for the key replayed above the prompt, and an allowlisted environment copied from the host's own (`PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_*`, `TMPDIR`, `SSH_AUTH_SOCK`). Wire ids are new; `SessionInfo.restored` is true until the session ends. Programs are not restarted. SSH and SFTP sessions are not snapshotted.

Client: when `HostClient::reconnect` sees a new host lifetime (`pid`, `started_at`) it lists the new host's sessions. A registered `SessionSink` whose `restore_key()` equals the `pane_tag` of a restored session gets `rebound(new_id)` and an `Attach` with its last size; every other sink gets `Error { kind: Gone }` as before.

## 4. SSH, SFTP and transfer RPC

`RpcCall` (tag `call`), answered by `RpcOk` or `RpcErr` with the same `req_id`.

| Area | Calls |
|---|---|
| Events | `SubscribeEvents`, `UnsubscribeEvents` |
| SSH connection | `SshConnect`, `SshDisconnect`, `SshTrustHost`, `SshAnswerPrompt` |
| Forwards | `SshForwardOpen`, `SshForwardClose`, `SshForwardRestart`, `SshForwardAnswerPrompt`, `SshForwardAttachHost`, `SshForwardDetachHost`, `SshForwardList`, `SshForwardSetPolicy` |
| SSH PTY and exec | `SshPtyWrite`, `SshPtyResize`, `SshExec`, `SshChown`, `SshCalculateSize`, `SshCopy`, `SshPrepareRemoteEdit`, `SshSaveRemoteEdit`, `SshCleanupRemoteEditTemp` |
| SFTP | `SftpOpen`, `SftpClose`, `SftpReadDir`, `SftpRename`, `SftpDelete`, `SftpMkdir`, `SftpCreateFile`, `SftpChmod` |
| Transfers | `TransferEnqueue`, `TransferCancel`, `TransferResolve`, `TransferRecoverConflict`, `TransferConfigure`, `ListTransfers` |
| Listing | `ListSshSessions` |
| Forward compat | `Unknown` |

`RpcValue` (tag `kind`, content `data`): `Unit`, `Text`, `SshConnected`,
`SftpHandle`, `Entries`, `JobId`, `Transfers`, `SshSessions`, `Forwards`,
`Exec` (stdout/stderr base64). `WireError.code` is the `LabonairError` variant
name or `None`. `TransferEnqueue` carries the owning `HostId`; every transfer
snapshot retains it for access checks on app-scoped retry commands.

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

### Pane-tree intents (v7)

`TreeIntent` (`labonair_layout::tree_intent`, JSON `{"kind": "<snake_case>", ...}`; `split_pane`, `close_pane`, `resize_split`, `reset_axis`, `move_pane`, `set_leaf_state`, `set_title`) is applied to the stored tab with the GPUI-free layout operations; leaf `{kind, state}` payloads stay opaque. Pane ids are the stored ones; new panes get `max(existing id) + 1`. `split_pane` and `close_pane` carry the client's `balance` decision (autobalance on and no pane below the minimum size) and the server settles the sizes with it. A stored tree has no `active` leaf (focus is per client), and the commit recomputes the tab's `scrollback_keys` from the new tree. Clients keep a per-tab map between these ids and their own runtime pane ids (`labonair_layout::tree_sync::PaneIdMap`) and compare a pushed tree with the one they last followed (`diff_trees`) to change only the panes that differ.

| Intent | Fields | Effect |
|---|---|---|
| `split_pane` | `pane`, `direction` (`up`/`down`/`left`/`right`), `new_leaf` | Insert `new_leaf` beside `pane` (`up`/`left` = before); new leaf becomes active |
| `close_pane` | `pane` | Remove the leaf; survivors keep their ratios |
| `resize_split` | `axis`, `boundary`, `fraction` | Move one divider |
| `move_pane` | `pane`, `target`, `edge` (`left`/`right`/`top`/`bottom`/`centre`) | Drop on an edge splits `target`; `centre` swaps |
| `set_leaf_state` | `pane`, `state` | Replace one leaf's opaque state |
| `set_title` | `title` (nullable) | Set the tab's user title |

Closing the last pane leaves no tab to show, so the host commits `RemoveTab` instead of storing an empty tree.

### Client side: `ServerWorkspace`

`labonair_workspace::server_workspace::ServerWorkspace` is the GPUI entity that speaks the Workspace API through the shared `HostClient` (`shared_client`, the same connection terminals use). `connect` starts the daemon if needed, installs the push sink and claims the startup Space; it is never called on construction. The held `StoredSpace`, its lease generation, the Space list and a `ConnectionState` (`Stopped`/`Starting`/`Connected`/`Failed`) are exposed read-only, with `ServerWorkspaceEvent::{ConnectionChanged, SpaceChanged, SpacesChanged}`.

The host is the only writer. `apply_changes` (an ordered chain of changes, each at the revision the previous one produced), `tree_intent`, `move_tab`, `join_space`, `create_space`, `claim_startup`, `list_spaces`, `scrollback_keys` and `leave` run the blocking client call on the background executor and never edit the local snapshot optimistically. A tab move commits one remove and one add in a single transaction, then the requesting window joins the destination. The snapshot changes only from the host's claim/join/create reply or a `WorkspaceChanged` push, applied by the pure `apply_batch` (stale revisions skipped; a revision gap or `requires_snapshot` triggers a reload of the Space). Automatic reconnect is not implemented: a failed request on a dropped connection sets `Failed`, and `connect` (the app's `Retry`) claims again.

`Workspace` (`crates/workspace/src/shared_workspace.rs`) is the consumer: it subscribes to the entity and reconciles its tabs with each pushed snapshot. Tab actions (new local terminal and SFTP tabs, close, move, rename, pin) go out as queued intents (`tab_intents.rs`) through `apply_changes`, pane actions on a stored tab (split, close pane, move, resize, reset) and leaf states (`set_leaf_state`, debounced per leaf) as `WorkspaceTreeIntent`s (`ServerWorkspace::tree_intent`) in the same queue: one at a time, each resolved against the newest snapshot and sent only after the push of the previous commit was applied; a `WorkspaceConflict` reloads the Space and retries the intent once. The remaining structure (new SSH, editor and command-opened tabs, the pane actions that stay direct) is still sent as the difference between its open tabs and the last reconciled snapshot, after the same wait (a push equal to what it sent is a no-op). A tab payload is a `PaneGroupSnapshot` (`title`, `pinned`, `tree`); a push that changes only title or pin state is applied in place, and a push that changes the tree is applied pane by pane (unchanged panes keep their views). On quit it sends the last changes through `QuitHandle::finish` and closes the connection.
