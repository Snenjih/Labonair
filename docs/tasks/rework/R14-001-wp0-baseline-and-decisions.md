# R14-001: Power-user platform WP0, baseline and decisions

## Status

`✅ Done` — documentation work package of
[`SPEC-power-user-platform-2026-12-02.md`](../../../SPEC-power-user-platform-2026-12-02.md).

## Owner

- Module: none (documentation and decision record; no code owner is touched).
- Capability-matrix row: [`../../modules.md`](../../modules.md).
- Composition entry point: None.

## Goal

Record the baseline gate result and the decisions the power-user platform
work depends on, and update the product and idea documents so later work
packages (WP1 onward) start from an agreed scope. The only code change is a
Linux-only lint fix in `crates/power` that the gate required.

## Scope

- In scope: `SPEC-power-user-platform-2026-12-02-progress.md` (baseline,
  progress rows, decisions), `docs/product.md` (local Lua scope decision,
  marketplace not approved), `docs/ideas/extensions-system.md` (supersession
  notice for code execution), this task file and its index row.
- Out of scope: any code change, ADR creation (ADRs are written by the WP that
  needs them), commits or pushes, Lua runtime spikes.

## Contracts and ownership

- Public domain values: None.
- Service traits or typed events: None.
- Registry contributions: None.
- UI surface: None.
- Shared UI-kit components: None.

## Dependencies

- Existing edges removed: None.
- New edges: None.
- Dependency verifier change: None.

## Persistence and migration

- Settings: None.
- Storage: None.
- Compatibility: None.

## User-visible behavior

- Canonical entry point: None (documentation only).
- Notifications: None.
- Inline errors/toasts: None.

## Implementation plan

1. Baseline gate on the unchanged tree (`scripts/check.sh`) → verify: result
   recorded as `BASELINE:` in the progress file.
2. Product and idea document updates → verify: `git diff --check`.
3. Progress file, decisions table and this task index → verify: rows present
   in the progress file and in `README.md`.

## Acceptance criteria

- [x] Baseline gate result is recorded in `SPEC-power-user-platform-2026-12-02-progress.md`.
- [x] `docs/product.md` records local Lua scope as an owner decision and states
      that marketplace, accounts, hosted service and remote index are not approved.
- [x] `docs/ideas/extensions-system.md` carries a supersession notice for the
      code-execution direction only; the rest of the document is unchanged.
- [x] Decisions D2 and D5a to D8 are recorded as proposed defaults; D1 and D5
      are recorded as owner-decided.
- [x] `git diff --check` passes.

## Notes and follow-ups

- Decisions D2 and D5a to D8 were not confirmed by the owner (autonomous
  session). Each must be recorded in its ADR when that ADR is written.
- The baseline gate failed on Linux (unused imports in `crates/power`); fixed by
  gating them to macOS.
- Next task ID: `R14-002` when the first code work package (WP1 settings) is
  started; create its task file from the template at that point.
