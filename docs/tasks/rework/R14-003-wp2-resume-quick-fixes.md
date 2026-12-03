<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 Snenjih -->

# R14-003: Power-user platform WP2, agent resume quick fixes

## Status

`🟢 Done` (gate-tested; native banner check open on headless Linux) — work
package WP2 of [`SPEC-power-user-platform-2026-12-02.md`](../../../SPEC-power-user-platform-2026-12-02.md).
WP2.1–WP2.3 are implemented; the progress rows are in
[`SPEC-power-user-platform-2026-12-02-progress.md`](../../../SPEC-power-user-platform-2026-12-02-progress.md).

## Owner

- Module: Terminal (`labonair-terminal`, resume table and agent identity) for
  the lookup; Workspace (`labonair-workspace`, restore policy in
  `crates/workspace/src/resume.rs`) for when a stored command runs.
- Capability-matrix row: [`../../modules.md`](../../modules.md).
- Composition entry point: `labonair_workspace::Workspace::restore_session` and
  `restore_shared_space_tabs`.

## Goal

Three observable fixes on the existing resume-on-restore path: a node/bun-wrapped
Claude Code pane gets `claude --continue`; Pi and OpenCode get a default
continue command (flags confirmed from their `--help`); and a restored space
never auto-runs more than one continue-latest command per program and directory.

## Scope

- In: `crates/terminal/src/resume.rs` (title-aware lookup, two defaults),
  `crates/workspace/src/resume.rs` (`AutoRunGate`, `continues_latest`, `Offer`
  note), `session_io.rs` and `shared_workspace.rs` (title and gate wiring),
  `views/terminal.rs` (optional note line in the resume banner).
- Out: WP8 Program Resume Protocol (per-pane session ids); SSH panes (no
  foreground process); live panes that are not restored; any settings key or
  storage format change.

## Contracts and ownership

- Public domain values: `labonair_terminal::resume::resume_command(process_name,
  title, user_commands)`; the title is the pane's OSC title.
- Service traits or typed events: None.
- Registry contributions: None.
- UI surface: the existing "Resume `command`?" banner in `views/terminal.rs`.
- Shared UI-kit components: existing `banner` and `button`.

## Dependencies

- Existing edges removed: None.
- New edges: None. `terminal/src/resume.rs` uses `terminal/src/agent.rs` inside
  the same crate.
- Dependency verifier change: None.

## Persistence and migration

- Settings: None. `terminal.resumeCommands` and `terminal.resumeOnRestore` keep
  their keys, defaults and meanings.
- Storage: None. The session file still stores the resolved command string.
- Compatibility: None.

## User-visible behavior

- Canonical entry point: pane restore (the resume banner, or an automatic run
  under `resumeOnRestore: auto`).
- Notifications: None added.
- Inline errors/toasts: None. The held-back banner carries a note line only.

## Implementation plan

1. `resume_command` takes the OSC title and resolves a detected agent
   (`Agent::detect_process`) → verify: `node_wrapped_claude_resolves_from_the_title`,
   `user_entries_for_the_wrapper_or_the_agent_apply_to_wrapped_claude` (the red
   run failed on both before the change).
2. Pi and OpenCode defaults → verify: `pi_and_opencode_continue_the_last_session`.
3. `AutoRunGate` per restored space in the restore loops; `Offer` gains a note →
   verify: `gate_*` and `only_commands_without_an_explicit_session_continue_latest`.

## Acceptance criteria

- [x] Ownership and public contract are explicit.
- [x] No unrelated module imports private implementation state.
- [x] No new registry, command, keymap, or UI-kit surface.
- [x] No new notification or error surface.
- [x] Focused tests pass (`labonair-terminal`, `labonair-workspace`).
- [x] `cargo fmt` and `cargo clippy --workspace --all-targets -- -D warnings` pass.
- [ ] Native check of the held-back banner note in a running window (headless Linux: not verified).

## Notes and follow-ups

- Pi and OpenCode flags were confirmed on 2026-12-02 from the installed CLIs,
  run with a temporary `HOME`: `pi --help` lists `--continue, -c` ("Continue
  previous session"); `opencode --help` lists `-c, --continue` ("continue the
  last session"). Nothing was installed and no real agent config was touched.
- User entries keyed by the raw process name still win over the detected agent
  entry, so existing `resumeCommands` behave as before. A user `claude` entry
  (or `""` to disable) now also applies to node-wrapped Claude Code.
- `AutoRunGate` is a stopgap that lasts for one restore. It counts only
  commands it restores; a live pane already running `claude` in the same
  directory is not counted. Explicit session ids are detected by token
  (`-s`, `--session*`). Removed by WP8.
- Both shared restore loops (`restore_shared_space_tabs` and the per-tab
  reconcile in `shared_workspace.rs`) create one gate per space loop;
  `restore_session` creates one gate per restore.
