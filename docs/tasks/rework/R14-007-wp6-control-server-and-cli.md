## Status

`Done`

## Owner

- Module: Automation control
- Capability-matrix row: [`../../modules.md`](../../modules.md)
- Composition entry point: app startup dispatch and shell control-handler registration

## Goal

Provide an opt-in same-user Unix control socket, stable request/event protocol, and headless-capable CLI for registered Labonair commands and workspace operations.

## Scope

- In scope: `labonair-control`, `labonair-cli`, `automation.controlSocket`, fail-closed SSH host policy, protocol and security docs/tests, early CLI dispatch.
- Out of scope: Lua and `init.lua` (WP7), resume records and `agent.session_reported` (WP8), extension loading (WP11).

## Contracts and ownership

- Public domain values and protocol: `labonair-control`.
- CLI parsing and presentation: `labonair-cli`.
- Product handlers: existing feature owners, registered through typed contracts and composed by `labonair-shell`.
- UI: no new permanent surface; the existing Settings and Command Palette surfaces control or explain the opt-in socket.

## Security and compatibility

ADR 0036 defines the same-user trust boundary, private socket modes, peer-uid checks, root refusal, 1 MiB frame limit, version 1 protocol, user-only/off-by-default setting, and fail-closed SSH host policy. The protocol is additive; breaking changes require a version bump.

## Implementation plan

1. Make MCP SSH host-policy reads fail closed and test blocked, missing, and database-error cases.
2. Add the user-only setting and the private Unix socket lifecycle with peer checks and root refusal.
3. Implement hello/request/response/event protocol and method descriptors; wire available typed owner handlers.
4. Add CLI parsing/client and dispatch at the beginning of `main` before app initialization.
5. Document methods/protocol/security and run focused negative tests plus `scripts/check.sh`.

## Acceptance criteria

- [x] Host policy fails closed for the existing MCP path; no SSH control methods are exposed yet.
- [x] Socket modes, same-uid acceptance, root refusal helper, settings gate, frame limit, and protocol version are tested.
- [x] In-process protocol tests cover request ids, malformed/oversized frames, and event subscription.
- [x] Process tests cover help/version, unknown arguments, temp-dir config check, and machine-readable config output; dispatch unit tests cover app startup and GUI flags.
- [x] Local terminal environment exposes the running binary directory through `LABONAIR_BIN_DIR` and prepends it to `PATH`.
- [x] Live generic command dispatch, pane target resolution, workspace list methods, keymap listing, and CLI `ls`, `new-tab`, `split`, `send`, and `send-key` use the owner registry. SSH input policy fails closed before dispatch.
- [x] `tab.new|focus|close|rename`, `pane.capture|focus|close|zoom`, `config.reload`, and `notify` are control methods. The CLI exposes capture, focus, close, zoom, rename, config reload, event filters, and shell completion; capture checks SSH host policy.
- [x] `pane.get|split|resize|set_label|send_text|send_key` are registered direct control methods with explicit target and argument validation.
- [x] CLI `run [--wait] [--keep-open] [--cwd DIR] -- CMD...` starts an argument-vector helper; `--wait` propagates the process exit code. CLI `wait` resolves pane/space selectors and watches terminal completion events; timeout errors explain that shell integration may be missing. Per-process sockets support stale `LABONAIR_SOCKET` fallback and `--instance PID` discovery.
- [x] CLI `capture --unwrap` prints only captured text, including as a JSON string when `--json` is set.
- [x] `Install Labonair in PATH` is an owner-contributed palette command. The Notifications action confirms the exact source and destination; installation revalidates and never replaces an existing path entry (ADR 0041; 3 focused CLI tests).
- [x] `scripts/check.sh` and `git diff --check` passed for the WP6 checkpoint.

## Notes and follow-ups

D5 is binding: the binary is called `labonair`. D5a's one-binary dispatch and D6's user-only/off-by-default socket are the proposed defaults adopted for implementation. Record unavailable macOS checks as open.

Current limitation: the direct CLI surface is partial. Use `do` or `api call command.run` for registered commands that are not exposed as direct CLI subcommands. macOS package behavior and the visible confirmation require native macOS verification.
