# R08-010 — Actionable notifications: tests and visual check

Status: in-progress
Owner crate: `labonair-notifications-core` (contract), `labonair-panel-scm` (publish/PR action)

## Goal

Notification actions and opt-in toasts ([ADR 0004](../adr/0004-notifications-and-problems.md)) are covered by focused tests. Implementation is in place: dropdown actions, Problems grouped apart from Activity, Source Control Publish offering the GitHub `/pull/new/<branch>` action.

## Open acceptance items

- [ ] Focused test: successful publish produces the pull-request action (`github_pull_request_url` in `crates/panel-scm/src/panel_scm.rs` has no publish-flow test).
- [ ] Focused test: action emits its typed event; an opt-in toast expires while the record stays in the dropdown (`toasts_expire_after_fixed_duration` exists; the action/dismiss path is not covered).

## Verification gates

cargo fmt --check, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace, scripts/check-crate-deps.sh, git diff --check (or `scripts/check.sh`).
