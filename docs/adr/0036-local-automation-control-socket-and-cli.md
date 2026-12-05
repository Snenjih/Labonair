# ADR 0036: Local Automation Control Socket and CLI

## Status

Accepted; settings path superseded in part by [ADR 0049](0049-move-control-socket-setting-to-general.md).

## Context

WP6 adds a same-user automation control surface alongside the public event contract in [ADR 0035](0035-public-automation-event-catalog.md). It can create, inspect, and control local panes, so its IPC boundary and host-policy checks must fail closed. It must not bypass owner command registration or expose credentials, tokens, clipboard contents, or resume commands.

## Decision

- Add `labonair-control` as the owner of the Unix-socket transport, bounded newline-delimited JSON protocol, method descriptors, and client/server framing. Keep Workspace and other product state behind typed handler contracts implemented by their owners and wired by the shell composition root.
- Add `labonair-cli` as the argument parser and text/JSON front end. `crates/app/src/main.rs` dispatches recognized CLI commands before logging, data migration, settings setup, or GPUI initialization. No arguments and GUI flags continue into the app; unknown arguments are usage errors.
- Store the per-instance socket under `<data_dir>/control/`, with the directory mode `0700` and socket mode `0600`. Verify peer uid on every accepted connection and refuse to start the listener when effective uid is root. Use a short socket basename and fail startup if the platform path limit cannot be met; do not fall back to a public or TCP listener.
- Gate the listener with the user-only `automation.controlSocket` setting, default `"off"`; project settings cannot enable it. Disabled is the initial and recovery-safe state.
- Use protocol version 1 with a hello followed by request/response/event JSON lines. Cap each frame at 1 MiB, reject malformed or oversized input, preserve request ids, and use additive evolution. No response returns secrets, clipboard contents, or agent resume command lines.
- The socket trusts processes running as the same OS user, consistent with [security.md](../security.md). SSH pane operations re-read `block_agent_access` and deny on a missing host row, database lock/query error, or blocked value. Apply the same fail-closed lookup to existing MCP SSH action checks.
- Record the proposed WP6 defaults without changing the owner-decided D5 command name: one binary (`labonair-cli` library + `labonair` executable), socket off by default, and no permission-bypass flags.

## Consequences

- `labonair-control` and `labonair-cli` are new crates with explicit graph entries. The app and shell remain composition roots; feature handlers stay in their owner modules.
- CLI subcommands can run without opening a window or migrating user data, though the binary may still have shared-library requirements from linking GPUI.
- Socket mode, peer identity, root refusal, frame limits, disabled behavior, unknown/ambiguous targets, and blocked-SSH behavior require negative tests.
- macOS and Linux peer-credential APIs and socket-path limits must be validated on their respective platforms; headless Linux tests do not establish macOS behavior.
