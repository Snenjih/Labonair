# 0025: Asynchronous Host-Control contract

## Status

Accepted

Relates to: [0009](0009-detached-session-host.md), [0010](0010-shared-workspaces-and-multi-client-detached-sessions.md), [0023](0023-protocol-v4-typed-errors-and-list-ids.md)

> **Update (2026-12-01):** a factual name change, not a decision change. The restore decision named `host_restore::decide` in the Restore bullet below; it now lives in `crates/workspace/src/session_lifecycle.rs` (`decide`, with the orphan rules of [ADR 0026](0026-session-lifecycle-close-quit-orphans.md)). The former `host_restore` module no longer exists.

## Context

Control of the detached session host (list, kill, ack, stop, restart) was spread over the UI crates and did blocking socket I/O on the GPUI foreground thread (audit R-02, P-04, C-05, F-06):

- `running_host`, `list_sessions`, `shutdown` (a `thread::sleep` polling loop) and per-pane `restore_hosted_pane` all ran in UI callbacks; restore called `list_sessions` once per hosted pane.
- `shared_client` held the process-global `SHARED` mutex across `ensure_daemon` (up to 4 s) and `reconnect` (up to 5 s hello timeout), so any other caller, including a UI-thread read, waited behind a slow start.
- Two restart loops with different semantics existed (`workspace/host_sessions.rs`, retry 5 s; `shell/background_host_service.rs`, retry 5 s with its own `blocking`/`running` helpers).

## Decision

- The `terminal` crate owns one asynchronous contract, `HostControl` (`crates/terminal/src/host_control.rs`): `status`, `list`, `kill`, `ack`, `remove_exited`, `stop_all`, `restart`. UI crates call only this; they do not touch the daemon socket for control.
- Methods are runtime-agnostic `async fn`s (the GPUI background executor is not a tokio runtime): the blocking socket work runs on a dedicated std thread and answers through a oneshot channel. Every call has a hard overall timeout (`CALL_TIMEOUT` 3 s, `RESTART_TIMEOUT` 10 s) and returns `Err` on a hung daemon. A timed-out worker ends by itself once the client's own socket timeouts fire; its late result is dropped.
- `list()` on a missing host is `Ok(empty)`; `status()` reports `HostState::NotRunning`; `kill`/`ack`/`stop_all` on a missing host are `Err`.
- `restart()` is the single restart loop: stop the host if there is one, then start with retry until a deadline. It does not save scrollback; callers that must do so before.
- `shared_client` holds `SHARED` only to read or replace the cached client. Connecting and starting are serialized by a separate `CONNECT` lock (concurrent first callers still start the daemon once; the connection state is re-checked after acquiring it). A slow handshake no longer blocks readers of the cache.
- Restore (R-02): `Workspace::apply_pending_shared_state` fetches the host's session list once per restore pass (bootstrap, shared-space sync, join) with `HostControl::list()` off the UI thread and applies the pending state on the next frame. Every hosted pane decides (`host_restore::decide`) from that one list. An error or timeout means "no live sessions": panes replay scrollback.
- Workspace commands (open/kill/recover background terminals, restart host, quit and stop all) await `HostControl` and apply results on the UI thread. Quit saves scrollback, then `stop_all()` (hard timeout, failure logged), then quits.

## Consequences

- No blocking daemon control I/O remains on the UI thread except the spots below.
- The settings status block, command palette and workspace share one contract and one restart semantics.
- A restore pass costs one extra frame while the list is fetched.

## Remaining blocking spots (known limit)

- Pane creation with `start = true` (`create_registry_session` and `adopt_hosted_session` in `workspace.rs`): `DaemonHost::connect` may start the daemon (up to 4 s) and `create_session` is a socket round trip, on the UI thread. `adopt_hosted_session` connects without starting, which is cheap after a prefetch (client already connected) but can still reconnect on a dropped link.
- SSH pane restore (`restore_hosted_ssh_pane`) still lists sessions per pane through `SshHostedHost`.
- Removal condition: an asynchronous pane-creation flow (reserve the pane, create the session off-thread, attach on completion) replaces these; then `DaemonHost::connect` is no longer called from UI code.
