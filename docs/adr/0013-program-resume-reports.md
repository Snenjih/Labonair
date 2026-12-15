# ADR 0013: Program resume reports (OSC 7577)

## Status

Accepted

## Context

A shell-emitted, authenticated OSC 7577 report (Program Resume Protocol revision 0.5) states which program and arguments a PTY runs. It carries argv and cwd, which are sensitive and must not reach workspace snapshots, recordings, logs, SSH environments or public events. Restore has no data-only argv launch path or escaped confirmation surface, so a report must not be turned into a shell command string.

## Decision

1. `labonair-terminal-core` owns the GPUI-free parser, validation, SHA-256 token authentication and typed reports (`resume_protocol`). The MAC and timestamp are verified before other fields are decoded. Unauthenticated or truncated reports are ignored; authenticated malformed reports invalidate the session's reports.
2. Each local PTY gets a fresh token, injected only into that PTY's environment as `OSC7577_TOKEN`. SSH sessions get none. The token is never serialized, logged, recorded or sent to clients.
3. `labonair-terminal-host` stores accepted reports in private per-session files under the data directory (owner-only permissions, atomic replacement). Report arguments travel only through the host control message, never through `SessionEvent`, bus events or the public automation catalog.
4. `labonair resume report` emits a report from the current PTY; `labonair resume wrap -- PROGRAM ARG...` reports, replaces itself with the program (same PID) and removes `OSC7577_TOKEN` first; `resume list` omits argv; `resume clear` removes one record.
5. The typed trust rules (`terminal.resumeRules`, user-only) and `resume_trust` evaluator are a pure decision function. Reports are never executed: restore does not consume them.
6. Resuming agent programs on restore is a separate mechanism, [ADR 0008](0008-session-lifecycle-and-restore.md), driven by the foreground-program table, not by reports.

## Consequences

- Reports are authenticated but untrusted input; any future launch needs a data-only argv contract, owner identity validation and an escaped confirmation UI first.
- Reports of an app-hosted session do not survive a host restart.
- Claude Code command hooks have no controlling terminal and cannot emit OSC 7577, so agent hooks cannot use `resume report`.
