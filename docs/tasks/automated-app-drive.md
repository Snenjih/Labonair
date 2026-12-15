# app-drive - Drive the running app automatically

Status: open
Owner crate: workspace tooling, labonair-control (ADR 0011)

## Goal

One command starts the Rust app on a throwaway data directory, performs a basic workflow and fails if it does not work. Today only `scripts/smoke-test.sh` runs and it does not exercise the UI.

## Open acceptance items

- [ ] Script that launches the explicit `target/**/labonair` binary (never `open -a`) with isolated data and config directories.
- [ ] Drive it through the control API: open a terminal tab, run a command, read the output, split, close, quit.
- [ ] Say which checks stay manual (rendering) in docs/testing.md.

## Verification gates

scripts/check.sh and git diff --check
