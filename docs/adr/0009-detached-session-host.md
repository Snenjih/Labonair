# ADR 0009 — Detached session host: terminals, SSH, and SFTP sessions can outlive the app

* **Status:** Accepted; multi-client exclusion superseded by [ADR 0010](0010-shared-workspaces-and-multi-client-detached-sessions.md)
* **Date:** 2026-11-13
* **Deciders:** project owner and implementation team
* **Related:** [`0008-onboarding-module.md`](0008-onboarding-module.md), [`0010-shared-workspaces-and-multi-client-detached-sessions.md`](0010-shared-workspaces-and-multi-client-detached-sessions.md), [`../modules.md`](../modules.md), [`../architecture.md`](../architecture.md), [`../security.md`](../security.md) §7

> **Update (2026-12-01): partially superseded by [ADR 0026](0026-session-lifecycle-close-quit-orphans.md) and clarified by [ADR 0024](0024-per-session-scrollback-and-per-connection-auth-sock.md).** The decision text above is unchanged; the notes below describe the current behavior.
>
> - **Decision 8 and the "Restore" note (ADR 0026):** superseded sentences: "unmatched sessions appear in a 'Recovered sessions' picker" and "offered once at startup" (clarified: the code opened them silently; now they are offered by one notification, "N background sessions found", per start, governed by `terminal.orphanSessions` with default `ask`; live orphans are never opened silently). Current behavior is in `crates/workspace/src/session_lifecycle.rs` and `crates/workspace/src/host_sessions.rs`.
> - **Decision 9 (ADR 0026):** superseded sentences: "Closing a detached terminal view only detaches that client" and "A hosted session is ended through an explicit global kill or its existing exit/acknowledgement lifecycle". Closing the last view of a session that no other view or Space references now ends it; the last view of an exited session acknowledges it.
> - **Implementation notes "Lifecycle in the registry" and "See / Manage Terminals" (ADR 0026):** "`TerminalRegistry::close` removes the local view and detaches a hosted session" is no longer the complete close behavior (Workspace follows `close` with a kill when the ADR 0026 table says so; the registry is unchanged), and "closing the tab detaches that view" and "closing through its pane detaches that view" are superseded in the same way.
> - **Decision 10 and the OS-integration notes (verified 2026-12-01):** "environment passed per spawn request, never inherited from the daemon" holds for pane sessions: the app sends its full environment with each create request (`full_env` in `crates/terminal/src/daemon_host.rs`) and the daemon starts the shell with `clear_env: true` (`crates/terminal-host/src/server.rs`). For SSH it holds since ADR 0024: the app sends its `SSH_AUTH_SOCK` per connect (`auth_sock` in `crates/terminal-host/src/proxy/mod.rs`) and the transport uses it for that connection only (`crates/ssh-transport/src/client.rs`). The daemon's own `SSH_AUTH_SOCK` is a fallback for requests that carry none. The daemon process itself still inherits the environment of the app that spawned it (`spawn.rs` does not clear it), so the implementation note "the daemon uses the `SSH_AUTH_SOCK` it inherited" is historical. On logging, the spawner starts the helper with stdin, stdout and stderr set to `/dev/null` (`ensure_daemon` in `crates/terminal-host/src/spawn.rs`); the daemon redirects stdout and stderr to `<data dir>/host/host.log` itself (`redirect_stdio` in `crates/terminal-host/src/bin/labonair-host.rs`) and rotates the file to `host.log.1` at 5 MiB.
> - **Restart of an incompatible host (ADR 0010, decision 12):** see the Update note in [ADR 0010](0010-shared-workspaces-and-multi-client-detached-sessions.md). Automatic paths never replace a running host.

## Context

Terminals, SSH sessions, SFTP sessions, and transfer jobs live inside the app
process. Quitting or crashing the app kills every shell, remote connection, and
running transfer. Users who run long-lived work (agents, builds, remote shells)
want them to survive an app restart, as with `tmux`, without giving up native
rendering, selection, and search. The seams to do this already exist: the
UI-free traits `SshConnectionService`, `SshPtyService`, `SshRemoteCommandService`,
`SshRemoteFileService`, `SftpSessionService`, `SftpBrowserService`,
`TransferService` (crates `ssh`, `sftp`, `transfers`) and the terminal
`RemoteSession` / `RemoteFeed` seam in `labonair-terminal`.

## Decision

1. **Optional background daemon `labonair-host`.** A small binary (no GPUI)
   owns PTYs, SSH/SFTP sessions, and transfer workers when the user opts in.
   The default mode is `app` (today's behaviour; no daemon is started, zero
   cost). Windows is deferred; everything is `cfg(unix)` and the setting is
   hidden elsewhere.
2. **Mode is a user setting and is fixed per session at creation.**
   `terminal.sessionHost: app | detached`. Changing it affects only new
   sessions; the registry may hold both kinds at once. SSH/SFTP choose at
   connect time; a transfer job belongs to the host of its SSH session.
3. **Crates, one owner (terminal).** `labonair-terminal-core` — the GPUI-free
   emulator, local PTY session, scrollback, and shell-integration bootstrap,
   extracted from `labonair-terminal`, which re-exports it so downstream
   import paths are unchanged. `labonair-terminal-host` — wire protocol,
   client, daemon library, `SessionHost` trait. Binary `labonair-host`. The
   daemon depends on `terminal-core` but never on GPUI. The theme-to-color
   bridge (`TerminalColorsExt::from_theme`) stays in `labonair-terminal`
   because it needs `labonair-theme` (GPUI); the daemon uses
   `TerminalColors::xterm_default()`.
4. **`SessionHost` trait.** `InProcessHost` wraps today's behaviour; the
   `DaemonHost` client talks to the daemon. `SessionBackend` in the terminal
   registry gains a hosted variant that reuses the `RemoteSession` /
   `RemoteFeed` seam, so the view layer does not learn about the daemon. SSH,
   SFTP, and transfers get thin proxy implementations of the existing traits;
   app code does not change.
5. **Two emulators.** The app keeps its local emulator as the render source
   (selection, search, scroll stay local). The daemon runs a shadow emulator
   that always parses, also while detached. On attach the daemon serializes
   its state as escape sequences (screen, scrollback, cursor, scroll region,
   all `TermMode` flags, title, cwd, prompt phase, alt screen) which the app
   feeds into a fresh emulator, then live bytes follow. The daemon resizes to
   the client size before the snapshot and finishes with a resize wiggle so
   TUIs redraw. A round-trip test (corpus to snapshot to fresh emulator,
   `render()` equal including modes) guards this.
6. **Wire format.** Unix socket, length-prefixed frames. PTY input/output is a
   hot frame (type byte, session id, length, raw bytes); control frames are
   JSON. A per-client bounded queue (1-4 MB) drops the live stream and
   resyncs with a fresh snapshot on overflow; the PTY reader never blocks.
   Idle cost is zero wakeups. Handshake carries `proto_version` and
   `min_compat`; the protocol is additive; incompatible daemons are offered a
   restart.
7. **Credentials and trust.** The app resolves keychain secrets and sends them
   in the connect request; the daemon keeps them in RAM only and never opens
   the keychain or writes them to disk. Host-key and authentication prompts
   are routed to the connection that initiated SSH connect; with no live owner
   the connection fails closed. A transfer conflict is actionable only for
   its enqueue owner; with no owner the job stays parked for explicit takeover
   and never auto-overwrites. See ADR 0010 for prompt IDs and recovery. TCP
   loss still ends an SSH connection (status "connection lost").
8. **Restore and resume.** The session snapshot stores `host_session_id` and
   `host_kind` per pane. Restore order: attach if alive in the daemon, else
   scrollback replay, then the resume hook. The daemon keeps its own registry
   and reconciles on app start; unmatched sessions appear in a "Recovered
   sessions" picker. On SIGTERM the daemon persists scrollbacks through
   `scrollback.rs`. The resume hook detects the foreground process and maps it
   through `terminal.resumeCommands` (defaults such as `claude` ->
   `claude --continue`), sent as `SessionOptions.startup_command`, governed by
   `terminal.resumeOnRestore: off | ask | auto` (default `ask`).
9. **Lifecycle.** App-bound tab close stops its local session. Closing a
   detached terminal view only detaches that client; a shared Workspace tab
   close removes the shared reference. A hosted session is ended through an
   explicit global kill or its existing exit/acknowledgement lifecycle, as
   specified by [ADR 0010](0010-shared-workspaces-and-multi-client-detached-sessions.md).
   Quitting the app only detaches; the palette command "Quit and stop all
   sessions" stops everything; `confirm_quit_with_active_sessions` is skipped
   for detached sessions. An exited shell stays `Exited(code)` until
   acknowledged, at most 24 h. The daemon exits after 60 s without sessions,
   jobs, or clients. Multiple app clients may attach to the same session;
   `Detached(Stolen)` is retained only for legacy protocol behavior. The host
   daemon remains single-instance via `flock` on `host.lock`.
10. **OS integration.** macOS: the app spawns the daemon (`setsid`, stdio to a
    log), not launchd, so TCC attribution stays with the app; the helper is
    copied to a versioned path in the data dir. Socket directory `0700`,
    socket `0600`, peer-uid check; long `sun_path` falls back to
    `/tmp/labonair-<uid>/`. The environment (PATH, `SSH_AUTH_SOCK`, ...) is
    passed per spawn request and never inherited from the daemon. Linux uses
    `XDG_RUNTIME_DIR`; `logind` `KillUserProcesses` may kill the daemon at
    logout and is documented.
11. **Settings and onboarding.** `terminal.sessionHost`,
    `terminal.resumeOnRestore`, `terminal.resumeCommands`, and the daemon
    scrollback limit (default 5000 lines) are ordinary settings; the Settings
    page shows daemon status and the session list with kill. Onboarding gains
    a step `onboarding.sessions` (ADR 0008) that writes the mode through the
    normal settings path.

At the time this ADR was accepted, multi-client mirroring was out of scope.
That exclusion is superseded by [ADR 0010](0010-shared-workspaces-and-multi-client-detached-sessions.md),
which accepts multiple local app clients and shared Workspace Spaces. The
remaining out-of-scope items are PTY fd migration between app and daemon, a
socket auth token (the peer-uid check and file modes are the boundary),
MCP/agent control while the app is closed, macOS notifications from the
daemon, and Windows.

## Consequences

* `labonair-terminal-core` is a new canonical sibling under the terminal owner
  (real dependency boundary: it must stay GPUI-free). `labonair-terminal`
  depends on it; `scripts/crate-graph.toml` records the edge.
* Downstream crates keep their `labonair_terminal::{engine, session, ...}`
  paths. One import changed: `TerminalColors::from_theme` / `from_palette`
  now need `labonair_terminal::TerminalColorsExt` in scope (the struct moved,
  the GPUI-dependent constructors cannot be inherent methods of a foreign type).
* The terminal registry keeps `SessionBackend` and can hold app-bound and
  hosted sessions side by side; closing the app is no longer equivalent to
  killing every session in detached mode.
* A long-lived process holding credentials in RAM is a new trust boundary: the
  security docs and negative tests (untrusted peer, host-key prompt with no
  client, conflict with no UI) are part of the implementation tasks.
* Behaviour in the default `app` mode must remain byte-for-byte identical to
  the pre-ADR terminal; `InProcessHost` exists to prove that.

## Implementation notes: app side (terminals)

* **Client.** `labonair-terminal-host::client::HostClient` is one synchronous
  socket connection per app process (a reader and a writer thread, request
  correlation by `req_id`, per-session `SessionSink` routing). `spawn::shared_client`
  is the process-wide instance; `DaemonHost` (`labonair-terminal`, because it returns
  the registry's `SessionBackend`) implements `SessionHost` on top of it.
* **Helper discovery.** `spawn::ensure_daemon` looks for `labonair-host` at
  `$LABONAIR_HOST_BIN`, next to the running executable (`target/{debug,release}`,
  `Contents/MacOS`) and in `Contents/Resources`, copies it to
  `<data_dir>/host/bin/labonair-host-<content hash>` (older copies are removed) and
  spawns that copy with `setsid`, stdio to `/dev/null`. `scripts/package-macos.sh`
  builds `labonair-terminal-host` with the app and puts the helper into
  `Contents/MacOS`. In development `cargo run -p labonair` does not build it: run
  `cargo build -p labonair-terminal-host` once (the notification on a missing helper
  says so and the pane falls back to an app-bound session).
* **Lifecycle in the registry.** This note describes the pre-ADR-0010
  behavior: hosted `close` killed the session while `close_all` and dropping a
  handle detached. Current behavior is that `TerminalRegistry::close` removes
  the local view and detaches a hosted session; `TerminalRegistry::kill` is the
  explicit global stop. `close_all` and dropping a handle detach. See ADR 0010.
  `has_running_shells` ignores hosted sessions.
* **Restore.** Pane snapshots carry `hostSessionId` and `hostKind` (`app` is the
  default and is not written). A pane attaches the daemon session that carries
  its scrollback uuid as `pane_tag` (unique per pane; ids restart with every
  daemon lifetime, so the stored id is only a tie-breaker). The tag is enough on
  purpose: an app killed before it saved leaves a snapshot without the ids, and
  replaying then would start a second shell next to the live one. Only when no
  session carries the tag do the scrollback replay and resume hook apply.
  Sessions nobody holds and no restored pane adopted are offered once at startup
  ("N background sessions found") and by `Terminal: Recover Background Sessions`.
  In detached mode the snapshot is also saved right after a pane or tab is
  created, not only on the 30 s timer and at window close.
* **See / Manage Terminals.** The palette command `terminal::Manage` opens a
  `Terminals` page listing every session of the host (`cwd . foreground job .
  state`). Enter switches to the tab that shows the session, or attaches a
  detached one as a new tab; closing through its pane detaches that view.
  Global stop remains an explicit kill action. The list is fetched off the UI thread
  when the palette opens.
* **Settings status block.** Settings > Terminal > "Background host" shows the
  host state, its sessions (Kill each), "Stop all sessions" and, for an
  incompatible host, "Restart host (N sessions end)". `labonair-settings-ui`
  owns the view and a UI-free `BackgroundHostService`; the shell adapts
  `DaemonHost` to it. Calls run on the tokio runtime (`spawn_blocking`), and the
  poll (3 s) runs only while the page is rendered.
* **Quit and Stop All Sessions** saves the session snapshot like a window close
  before it stops the host and quits.
* **Hosted panes.** The local emulator is built with the same `EmulatorConfig`
  as a local pane (`SessionOptions::emulator_config`). Live hosted output (not
  snapshot or resync bytes) feeds the agent output tap, so MCP/agent terminal
  tools work on hosted terminals. `foreground()` answers from a cache refreshed
  on a background thread (3 s), so a hung daemon never stalls the UI.

## Implementation notes: daemon side (SSH, SFTP, transfers)

* **Seam.** `server::HostServices` bundles the UI-free trait objects the daemon
  drives (`SshConnectionService`, `SshPtyService`, `SshRemoteCommandService`,
  `SshRemoteFileService`, `SshTunnelService`, `SftpSessionService`,
  `SftpBrowserService`, `TransferService`) plus the `EventBus` they report on.
  `labonair_terminal_host::stack::concrete_services` wires the same adapters
  the app composes in `labonair-shell`; tests inject fakes. A host built
  without services refuses every service call. This is why `labonair-terminal-host`
  depends on `labonair-ssh-transport`, `labonair-sftp-ssh` and
  `labonair-transfers-ssh` (the daemon is its own composition root).
* **Wire.** Request/response is `Message::Rpc { req_id, call: RpcCall }`
  answered by `RpcOk { req_id, value: RpcValue }` or `RpcErr { req_id, error:
  WireError }` (answers may arrive out of order). `RpcCall` mirrors the traits
  1:1 (`SshConnect`, `SshDisconnect`, `SshTrustHost`, `SshPtyWrite`,
  `SshPtyResize`, `SshChown`, `SshCalculateSize`, `SshPrepareRemoteEdit`,
  `SshSaveRemoteEdit`, `SshCleanupRemoteEditTemp`, `SshTunnelStart/Stop/Active`,
  `SftpOpen/Close/ReadDir/Rename/Delete/Mkdir/CreateFile/Chmod`,
  `TransferEnqueue/Cancel/Resolve`) plus `SubscribeEvents`, `UnsubscribeEvents`,
  `TransferConfigure`, `ListTransfers`, `ListSshSessions`. `WireError.code`
  carries the `LabonairError` variant so typed errors survive the wire.
* **Events.** Service events arrive as `Message::BusEvent { name, payload }` in
  the shape of the in-process bus (`ssh_connect_log`, `known_hosts_warning`,
  `auth_required`, `passphrase_required`, `session_established`,
  `ssh_connection_lost`, `sftp_ready`, `transfer_progress`, `transfer_step`,
  `file_conflict`, `file_error`), so the app proxy re-emits them on a local bus
  and the existing `SshEventSourceAdapter` / `TransferEventSourceAdapter` work
  unchanged. They are sent only to connections that called `SubscribeEvents`,
  which first replays the current state (live SSH sessions and transfer jobs
  with steps and pending decision state) and then streams live events.
  Host-key prompts and v2 actionable transfer prompts are connection-owned;
  other v2 subscribers receive read-only transfer state.
* **SSH PTY.** `SshConnect` creates a hosted session (`Source::Ssh`: shadow
  emulator fed by the transport's output sink; input and resizes go to
  `SshPtyService`). It uses the same multi-client
  `Attach`/`Snapshot`/`Resync`/`Detach`/`Ack` machinery as a local terminal and
  appears in `ListSessions`. Input bytes are
  converted to UTF-8 text because `SshPtyService::write` takes a `String`.
* **Credentials.** `SshConnectParams` carries `password`, `passphrase` and an
  `SshHostSnapshot` (host row, jump host, credential rows, resolved secrets).
  The daemon loads them into an in-memory SQLite database and
  `SecretsState::in_memory()`; nothing is read from the app's database or secret
  store and nothing is written to disk. `Debug` of every carrier redacts
  secrets. Tunnels need the same snapshot (`SshTunnelStart.host`). The daemon
  uses the `SSH_AUTH_SOCK` it inherited when it was spawned.
* **Fail closed.** A host-key prompt with no live owner, or an owner
  disconnecting with a prompt open, calls `trust_host(.., false)` even if
  another event subscriber remains. Tunnels and jump hops never prompt (they
  fail fast in the transport).
* **Transfers.** The worker lives in the daemon; the daemon keeps a
  `TransferRegistry` for replay and `jobs_active` (queued, running, paused or
  parked jobs keep the daemon alive; its auto-resolve answers are ignored).
  While no client is subscribed a configured `overwrite` default is downgraded
  to `ask`. A conflict is routed only to its enqueue owner and parks until that
  owner, or a later explicit takeover, resolves it with a one-use request ID.
  Local paths in
  `TransferEnqueue` and `Ssh{Save,Cleanup}RemoteEdit` must be absolute (or
  `~`-prefixed). History is in memory only, as in the app; finished jobs are
  dropped from the daemon once replayed to a subscriber.
* **Connection loss.** `ssh_connection_lost` turns the hosted session into an
  `Exited`-like state and sends `Message::ConnectionLost { session, reason }`
  (also on a later attach). The session stays until `Ack` (24 h at most); the
  daemon never reconnects. Keepalive defaults to 25 s x 3 when the request
  leaves it open.

## Implementation notes: app side (SSH, SFTP, transfers)

* **Proxies.** `labonair_terminal_host::proxy::DaemonServices` implements the
  eight service traits over the shared `HostClient` (`rpc` is async and never
  blocks the reader: replies arrive out of order, an `SshConnect` may wait
  minutes for a host-key answer). On creation it subscribes to the daemon's
  events (re-subscribing after every reconnect) and re-emits each `BusEvent`
  on the app's `EventBus`, so `SshEventSourceAdapter` and
  `TransferEventSourceAdapter` are unchanged. The crate stays GPUI-free;
  `labonair-shell` is the only composition root (`session_host.rs`).
* **Host choice at connect.** `proxy::router::RoutedServices` wraps the
  concrete in-process services. A new connection goes to the daemon when
  `terminal.sessionHost = detached` (`ensure_daemon`; failure -> notification
  and the connection stays in the app), else it never touches the daemon. The
  session -> host map keeps later calls (trust, PTY, SFTP handles, remote
  edits) on the owning host; transfer jobs follow the host of their SSH session
  and a job the app never enqueued (replayed after a restart) belongs to the
  daemon. Tunnels follow the host id's last connection. `TransferConfigure` is
  sent from the app's transfer settings before every daemon connect.
* **Credentials.** `proxy::snapshot::build` reads the host, its (single-hop)
  jump host, referenced credentials and exactly the secrets `ssh_connect`
  would read from the app's own database and secret store.
* **Hosted SSH panes.** With `detached` the pane is a `SessionBackend::Hosted`
  created by `labonair_terminal::SshHostedHost` (same `HostedLink` states and
  banners as a local hosted pane); the connect call still goes through
  `SshConnectionService`. The pane tag is the SSH session id. `ConnectionLost`
  prints the humanized reason into the pane and uses the existing
  "connection lost" state; closing the tab detaches that view, while explicit
  kill ends the shared session (acknowledging a lost one); quitting only
  detaches, and hosted SSH panes do not trigger the
  quit confirmation. Pane snapshots store `scrollbackId = <ssh id>`,
  `hostSessionId`, `hostKind: detached`; restore matches `ListSshSessions`
  (wire id, pane tag, host id) and adopts the session instead of connecting
  again, else the normal reconnect flow applies.
* **`ListSessions`** no longer lists SSH sessions without a pane tag (SFTP
  browsers, agent-opened tabs): they are not terminals to recover. They stay
  visible through `ListSshSessions`.
* **Other readers of the in-process session map.** `RpcCall::SshExec`
  (`SshExecService`, base64 stdin/stdout, new dependency `base64` in
  `labonair-terminal-host` for that) serves them for daemon sessions, through
  `labonair_ssh_transport::hosted` (a `OnceLock` of `SshHostedAccess` installed by the
  shell; without it every lookup is `None` and the in-process paths are
  untouched): remote git (`GitExecutor`), snippet runs and the MCP bridge
  (PTY write and `agent_tap`, fed from the client-side live stream).
  Limits for daemon-hosted sessions: snippet output arrives when the command
  ends (not streamed) and a running snippet cannot be cancelled.
* **Known limits.** SFTP-only connections left behind by a crash stay in the
  daemon until the app disconnects them (the daemon is not allowed to idle
  while sessions exist); there is no UI for them yet. The router's
  `attach_running_daemon` joins a running daemon at startup so the transfers
  panel shows live jobs again.
