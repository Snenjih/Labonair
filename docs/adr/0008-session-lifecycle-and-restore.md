# ADR 0008: Session lifecycle and restore

## Status

Accepted

## Context

A session lives exactly as long as its pane, and must come back after the host dies (kill, crash, update, reboot).

## Decision

1. **A session lives as long as its pane.** Closing a pane or tab ends its session (an exited one is acknowledged). The only exception is a pane that moved: a persisted tab of another Space or tab still references the session. A foreground job asks first through the existing close confirmation, regardless of `confirmCloseTerminalTab`. There is no Detach action. A pane that is only switched out (its Space is left) or moved detaches: its terminal and SSH connection keep running in the host, and the pane attaches again by its tag when the Space is rejoined. Only closing ends the SSH connection, through the host session's end.
2. **Closing a Space** follows this rule for its tabs when the Space is deleted ([ADR 0007](0007-server-authoritative-workspace.md)); a Space that survives for another participant keeps its panes and sessions.
3. **Quit, crash and window close do not end sessions.** The app only disconnects; `general.serverLifetime` (`detached` | `tiedToApp`) decides whether the server, and with it every session, stops. `Terminal: Quit and Stop All Sessions` stops the host. A quit confirmation about ending sessions appears only with `tiedToApp`, a live session and `confirmQuitWithActiveSessions`. Independently of sessions and settings, every quit path asks while a remote edit holds changes the server has not accepted, because its temporary copy does not survive the app.
4. **No orphans.** At startup and after joining a Space the app ends live host sessions that no pane holds, nothing else is attached to and no Space references, and acknowledges exited ones. `See / Manage Terminals` lists sessions with Open and Close.
5. **One restore switch.** `general.sessionRestore` is the only restore setting. On: the server keeps its Spaces, tabs and panes and, after a server restart, recreates local sessions from `sessions.json`; panes reattach by key. Off: nothing is restored after a server restart and shared Space records are purged.
6. **Agents resume automatically.** With `sessionRestore` on, a pane attached to a session the restarted server recreated (`SessionInfo.restored`, new wire id) whose last saved foreground program was a known agent (`claude`, `codex`, `pi`, `opencode`; `terminal.resumeCommands` extends the list) gets its resume command typed into the restored shell once. A command that only continues the latest session of a program in a directory runs for one pane per (program, directory); further panes get the one-click resume banner. An app restart against a running server never re-runs it (the session id is unchanged). Program reports use the OSC 7577 protocol ([ADR 0013](0013-program-resume-reports.md)).

7. **Snapshot file.** The host keeps `<host dir>/sessions.json` (private host directory, mode 0600, written with `labonair_util::fs::atomic_write`): integer `schema`, a `restore` flag and one entry per live local session with a pane tag. An entry holds the restore key, shell program and arguments, working directory, grid size, label, block-terminal flag and scrollback limit. It holds no environment values, startup command, scrollback or resume reports.
8. **Restore key.** The key is the session's `pane_tag`, the pane's scrollback uuid sent in `CreateOptions.pane_tag` (equal to `persist_key`). Sessions without a pane tag and exited sessions are not snapshotted.
9. **When written.** Debounced (about one second) after a session is created, exits or is removed, changes directory (OSC 7) or size, or the `restore` flag changes; synchronously on SIGTERM/SIGHUP. A write equal to the last one is skipped.
10. **Graceful versus crash.** A session closed on purpose (`Kill`, `Ack`) leaves the next write. `Shutdown` and an idle exit delete the file. SIGTERM/SIGHUP writes the final snapshot and keeps it, like scrollback persistence on that path. SIGKILL, a crash or power loss leave the last debounced write. A server that stops because its last client quit under `tiedToApp` keeps the file only when `restore` is true.
11. **Restore on start.** `Server::bind` reads the snapshot before serving anyone and, when `restore` is true, creates one local session per entry with the same restore key, saved size, arguments and label, the saved shell (fallback: `$SHELL`, then `/bin/zsh`) and saved directory (fallback: `$HOME`). Persisted scrollback for the key is replayed above the new prompt. A restored session reports `restored: true` in `SessionInfo`; wire ids are new.
12. **Environment.** A restored shell gets an allowlist copied from the host's own environment (`PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_*`, `TMPDIR`, `SSH_AUTH_SOCK`) plus what terminal-core always sets (`TERM`, `COLORTERM`, `TERM_PROGRAM`, the OSC 7577 token).
13. **Shells only.** The restored session is a plain login shell, also for sessions spawned as a program. Restarting agent programs is this ADR.
14. **`general.sessionRestore`** is sent with the startup claim (`WorkspaceClaim.restore`); the host stores the latest value in the snapshot (default `true` before any claim) and restores sessions only when it is true. With it false, shared Space records are purged when the last lease is released or a claim finds no live lease.
15. **Newer schema.** A snapshot whose `schema` is greater than the host knows is ignored and never overwritten or removed for that host lifetime; invalid or older files are treated as absent and replaced.
16. **Client.** When the client sees a new host lifetime ([ADR 0006](0006-session-host.md)) it lists the new host's sessions. A registered pane whose restore key matches a restored session's `pane_tag` is rebound to that session id and attached; any other pane is told the session is gone (`HostedLink::SessionLost`). A pane in `HostStopped` is rebound by the next connection to a started host.
17. **Out of scope.** SSH and SFTP sessions are not snapshotted; they keep their reconnect behaviour.

## Consequences

- One lifecycle for hosted sessions: pane exists, session exists.
- Two agent panes in one directory resume as one auto-run plus one banner, not as two distinct conversations; resuming a specific conversation needs the agent to report its session id.
- Ending unheld sessions at startup is destructive by design; it only touches sessions no pane, Space record or other client holds.
- After a crash, reboot or update restart each local pane's shell returns in its last directory and size under the same pane key.
- A write loses at most the last second of changes on a crash.
- Shell history, aliases and variables set after start are gone (a new shell process); persisted scrollback is replayed only if the host had a chance to write it (SIGTERM).
- The snapshot reveals cwd and program paths in a 0600 file in the private host directory, the same exposure class as the workspace store.
