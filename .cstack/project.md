# Project

## Goal
Fast, keyboard-first native Rust/GPUI Dev-Op workspace (terminal, SSH, SFTP, editor, Git, AI).
macOS first. Full contract including non-goals: docs/product.md.
Not: a plain terminal emulator, a traditional IDE, anything web-based, a hosted service or marketplace.

Priority on conflict: architecture/ownership > stability > performance > feature speed.

## Stack and commands
Rust 1.95.0 (rust-toolchain.toml), GPUI.
- Full gate (verified): `scripts/check.sh`
- Single test: `cargo test -p <crate> <name>`
- Run (unverified): `scripts/dev.sh [--release]` (also builds session host and CLI)
- Package (unverified): `scripts/package-macos.sh [--dmg]`

## Architecture
One capability, one owner, one canonical crate under `crates/`. `app` and `shell` only compose.
Details: docs/architecture.md. Where new things go: docs/modules.md.

## Where things live
- Tasks: `docs/tasks/<ID>-<slug>.md`, template and index in docs/tasks/README.md; delete when done
- Ideas: `docs/ideas/`; unscheduled items: TODO.md
- Specs and concepts: docs/specs/, docs/concepts/ (create on first use; delete when implemented)
- Decisions: docs/adr/NNNN-title.md, format in docs/adr/README.md
- Audits: docs/audit/ (create on first use)
- Logs: `.cstack/log/` (not committed)

## Rules
CLAUDE.md applies. In addition:
- Ask before touching release or packaging: versions, tags, release.yml, signing.
- Git: commit on a feature branch without asking; push, PR and merge only when told.
- Never start the Tauri app (`open -a Labonair`); `reference/` is read-only; no secrets.
- Stop and ask when a change would contradict an existing ADR.

## Safeguards
- `scripts/check.sh` (local and macOS CI); guards listed in docs/lint-rules.md
- Verify skill: none. Visual checks are manual: docs/testing.md, docs/tasks/native-verification.md
- Gaps: no automated UI verification; Linux CI is informational only
