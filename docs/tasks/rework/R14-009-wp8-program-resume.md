## Status

`✅ Done` — phase one is implemented. Restore launch, app-hosted lifecycle, complete record management, and agent-hook reporting are explicitly deferred by ADR 0044.

## Owner

- Module: Terminal / Workspace resume behavior
- Capability-matrix row: [`../../modules.md`](../../modules.md)
- Composition entry point: terminal engine protocol, host daemon, Workspace restore flow

## Goal

Restore only programs that report a valid, user-trusted resume request, with private durable records and an inspectable per-pane decision.

## Scope

- In scope: OSC 7577 parser and authenticated records, trust rules, owner lifecycle, detached-host parity, resume CLI/inspection, agent reporting integration, and restore matrix.
- Out of scope: project-provided scripts and automatic execution of untrusted resume commands.

## Contracts and ownership

- Parser, record types, and trust decisions: terminal-owned GPUI-free contract.
- Record persistence and detached-host state: terminal-host daemon owner.
- Resume launch and user confirmation: terminal / Workspace owner adapters.
- CLI exposure: `labonair-cli`; stable IDs and schemas through `labonair-control`.
- Normative wire protocol: OSC 7577 revision 0.5 as re-verified on 2026-12-02; protocol security policy in ADR 0043 and phase-one deferrals in ADR 0044.

## Persistence and migration

- Records: private `0600` files under the user data directory; arguments are sensitive and never enter workspace DB change logs, events, or logs.
- Master setting remains `terminal.resumeOnRestore`; new rules and saved records are user-only.
- Detached host owns tokens and records and forwards only typed report/result fields to the local app; never forward tokens over SSH.

## User-visible behavior

- Canonical entry point: `terminal.resumeOnRestore` plus the restored pane banner and `labonair resume list|report|clear`.
- Notifications: use the Notifications registry for invalid/trust/configuration errors; do not include resume command contents unless the user explicitly opens the escaped confirmation.
- Inline errors/toasts: None.

## Implementation plan

1. **Done:** Implemented OSC 7577 parser and sequence builder, SHA-256 token check, strict validation, and ignore/reject/accept semantics against official revision 0.5. Verified official Neovim and clear vectors; seven parser tests cover negative MAC/time, authenticated malformed reports, unknown keys, and monotonic owner time.
2. **Partial; remaining lifecycle deferred by ADR 0044:** Every local PTY gets a fresh token held by the emulator sniffer and present only in that PTY's initial environment. Detached host writes/clears private per-owner records and forwards only a typed private result message. App-hosted durable record storage, PID/start-time validation, crash/owner-exit cleanup, and daemon restore tests remain deferred because app-hosted mode has no persisted session identity to attach the records to.
3. **Trust evaluation done; launch deferred by ADR 0044:** Added typed user-only `terminal.resumeRules` and pure trust evaluation for canonical executable/cwd, directory confinement, argv prefix, explicit flag action/arity, bypass-flag removal, and confirmation reasons. Detached CLI can list, clear, emit a validated report, and run `resume wrap`, which reports then `exec`s without forwarding the token. Restore has no direct-argv runner or escaped confirmation surface, so reports cannot execute during restore.
4. **Done:** Added [`../../resume.md`](../../resume.md), a restore matrix with code/test evidence and explicit app-hosted crash, zoom, and foreground-process limitations. Native verification limits are stated per row.
5. **Deferred by ADR 0044:** App-hosted record persistence, secure restore launch, complete record management, and agent-hook reporting require runtime contracts that do not exist yet; reasons and removal conditions are recorded in the ADR and [`../../resume.md`](../../resume.md).

## Acceptance criteria

- [x] Ownership and public contract are explicit.
- [x] No unrelated module imports private implementation state.
- [x] Registry and command/keymap contributions use stable IDs.
- [x] No shared control was added; the terminal-core evaluator stays GPUI-free.
- [x] No new toast or inline feature error surface was added.
- [x] Protocol tests cover official vectors, strict parser negatives, ignore/reject behavior, and that only a token-owning emulator emits a report.
- [x] Implemented trust decision paths have focused tests; exhaustive symlink-change, launch, and owner-lifecycle tests are deferred with those runtime contracts by ADR 0044.
- [x] Token-owning PTYs emit their own reports and detached records are pane/owner scoped; cross-pane restore launch and app-host persistence are deferred by ADR 0044.
- [x] Restore matrix covers tabs, split ratios, cwd, labels, scrollback, editor/SFTP tabs, zoom, active tab, and SSH reconnect.
- [x] `scripts/check.sh` and `git diff --check` pass on the final tree.

## Notes and follow-ups

The public specification is still a draft and may change; only implement against its current revision and document the revision/date. The current [official Claude Code hooks reference](https://code.claude.com/docs/en/hooks) says hooks have no controlling terminal and cannot open `/dev/tty`; `terminalSequence` only accepts other OSC families. Claude hook reporting is deferred until a token-safe control-socket report path is designed. No unverified agent integration is included.
