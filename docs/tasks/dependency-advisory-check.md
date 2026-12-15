# dependency-advisories - Check dependencies against security advisories

Status: open
Owner crate: workspace tooling (`scripts/`, CI)

## Goal

A dependency with a known advisory fails a check instead of going unnoticed.

## Open acceptance items

- [ ] Choose the tool (`cargo deny` or `cargo audit`), pin its version and install it in CI.
- [ ] Triage the first run; every ignored advisory states why.
- [ ] Decide where it runs (the gate or a scheduled CI job, since new advisories appear without a code change) and register it in docs/lint-rules.md.

## Verification gates

scripts/check.sh and git diff --check
