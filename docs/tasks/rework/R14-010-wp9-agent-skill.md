# R14-010 — WP9 Agent Skill

## Status

Done

## Owner

- Module: CLI / agent integration
- Capability matrix: [`../../modules.md`](../../modules.md)
- Composition: `labonair-cli` with the shell's Notifications confirmation adapter

## Goal

Provide a version-current `labonair` skill for Claude Code and Codex with safe,
inspectable setup and removal commands.

## Contract and persistence

- CLI: `labonair skill setup|status|remove|show` with `--agent`, `--dry-run`,
  `--project`, `--force`, and `--json`.
- User paths honor `CLAUDE_CONFIG_DIR` and `CODEX_HOME`; project scope writes
  only under the current project directory.
- No settings file is edited in this phase. No agent hooks are installed.
- ADR: [0045 — User agent-skill installation](../../adr/0045-agent-skill-installation.md).

## Acceptance

- [x] Setup is idempotent and preserves unrelated files.
- [x] Foreign content is never replaced without `--force`; removal deletes only
  exact Labonair-generated content.
- [x] Supported Claude/Codex targets report `current`, `outdated`, `missing`,
  `foreign`, and `unreadable` accurately. Unknown `--agent` values are usage
  errors; `unsupported` is reserved because this phase has no unsupported
  enumerated target.
- [x] `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `--project`, dry-run, and JSON output
  are covered with temporary directories.
- [x] Palette action displays exact target paths and writes only after the
  user activates Install.
- [x] Current native confirmation is documented as unverified on headless Linux.
- [x] Focused CLI tests, `cargo check -p labonair-shell -p labonair-cli`,
  crate-dependency check, and `git diff --check` pass. The full workspace gate
  is run at the end of the power-user work batch.

## Deferred

Hooks are not installed because the supported skill folders do not define a
shared lifecycle hook surface, and the WP8 report hook lacks a token-safe
pane-owner API. `terminal.agentSessionNaming` requires the same ownership
bridge and is deferred by ADR 0045. The specification's `unsupported` status
is retained as a reserved value; no supported target currently needs it.
