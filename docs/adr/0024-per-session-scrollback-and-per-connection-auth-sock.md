# 0024: Per-session scrollback and per-connection ssh-agent socket

## Status

Accepted

Relates to: [0009](0009-detached-session-host.md), [0023](0023-protocol-v4-typed-errors-and-list-ids.md)

## Context

- `detachedScrollbackLines` reached the daemon only in the first process-wide `Hello`; every later `Hello` overwrote the daemon-global default, with no upper bound. A changed setting never reached a running daemon, and one client could change the default of another's sessions. (audit B-07)
- The daemon authenticated with its own `SSH_AUTH_SOCK`, i.e. the environment of whatever process started it, which is often not the agent of the app that connects now. (audit B-08)
- Sessions without a pane tag persisted scrollback under a key derived from the per-daemon-lifetime wire id (starts at 1), so a new daemon lifetime overwrote an older session's file; `scrollback::save` also returned `Ok(())` for invalid keys. (audit B-14)

## Decision

No `PROTO_VERSION` bump; all changes are additive and serde-defaulted.

- Scrollback: `CreateOptions.scrollback` and `SshConnectParams.scrollback` already existed on the wire and were honoured by the daemon. The app now fills them from the live `detachedScrollbackLines` at session-creation time (`DaemonHost::connect` / `DaemonServices::shared` receive the current setting on every call). The daemon clamps every per-session value to `1..=MAX_SCROLLBACK_LINES` (200 000, the settings maximum).
- The `Hello` value is only the default for sessions that send none: the first `Hello` that carries one sets it (clamped); later Hellos no longer overwrite it. Existing sessions are never touched.
- `SshConnectParams.auth_sock: Option<String>` (and `SshConnectRequest.auth_sock`) carry the app's `SSH_AUTH_SOCK`, read at connect time by the app-side proxy. The transport scopes it to the connect via a task-local (no process-global env mutation; the daemon is multi-connection) and falls back to its own `SSH_AUTH_SOCK` only when absent or empty.
- Untagged hosted sessions persist under a random UUID instead of a wire-id key; pane-tag keys are unchanged. `scrollback::save` returns an error for invalid keys and callers log it with `tracing::warn!`.

## Compatibility

| Client | Daemon | Result |
|---|---|---|
| new | old (v1..v3) | unknown `auth_sock` is ignored (daemon env agent, as before); `scrollback` already honoured |
| old | new | no `scrollback`/`auth_sock`: default from the first Hello, daemon env agent (as before); values above 200 000 are clamped |

## Consequences

- Untagged sessions' persisted files are no longer reused across daemon lifetimes (they were never matched to a pane anyway); orphans fall to the existing scrollback cleanup.
- A setting change applies to sessions created afterwards, not to running ones.

## Removal condition

None; the `Hello` scrollback default can go when no v<4 client remains.
