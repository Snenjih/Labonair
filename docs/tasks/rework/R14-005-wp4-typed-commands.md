<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 Snenjih -->

# R14-005: Power-user platform WP4, typed command arguments, targets, results

## Status

`✅ Done` (both steps; visual verification open, headless). Work package WP4 of
[`SPEC-power-user-platform-2026-12-02.md`](../../../SPEC-power-user-platform-2026-12-02.md);
decision in [ADR 0034](../../adr/0034-typed-commands-and-public-ids.md).

## Owner

Command palette: `labonair-command-palette-core` (schema, invocation, result) and
`-runtime` (handlers, runtime commands). Keymap: argument bindings. Concrete
commands belong to their capability owners; the shell only routes.

## Scope

- Step 1: contracts, typed and runtime handler registries, `keymap.json`
  argument objects with load validation, shell routing and error notifications.
- Step 2: arguments for `tab::NewTerminal`, `pane::Split*`, `pane::Resize*`,
  new `pane::SendText`/`SendKey`/`SetLabel`, `tab::Select`, `tab::Rename`, open
  project/file/SFTP/SSH (path or host id, never secrets); public UUID ids and
  persisted pane labels.
- Out: CLI, Lua, MCP front ends.

## Dependencies

No new internal crate edges (`serde_json` added to the two command crates).

## Persistence and migration

Step 1: `keymap.json` accepts `["ns::Action", {args}]` (additive). Step 2: an
optional pane label in snapshots and shared pane records.

## Remaining limits

- Other focused-pane commands (close, clear, zoom, move) take no target yet.
- The SSH `block_agent_access` check for CLI/MCP input belongs to WP6 (marked
  in `workspace/src/command_exec.rs`).
- Execution on a live Workspace has no automated test; parsing, registry path,
  target resolution and label persistence do.

## Acceptance

Registry, handler and validation tests without launching the app; every argument
command callable from palette, keymap and a test harness; existing bindings
behave as before.
