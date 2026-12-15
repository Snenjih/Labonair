# R07-007 — Enforce transitional-edge review and expiry

Status: open
Owner crate: repository governance (`scripts/check_crate_deps.py`, `scripts/crate-graph.toml`)

## Goal

Every `[[transitional_edge]]` in `scripts/crate-graph.toml` (6 today) is auditable and time-bounded, and the checker enforces it. Today the fields (`removal_condition`, `removal_task`, `review_trigger`, `last_reviewed`, `review_interval_days`) exist in the manifest but no script reads them.

## Open acceptance items

- [ ] `check_crate_deps.py` rejects a transitional edge that is not a real Cargo dependency, lacks one of the five fields, or has `last_reviewed + review_interval_days` in the past.
- [ ] `removal_task` points at an existing file (or is replaced by a plain `removal_condition` only, if tasks stay this small).
- [ ] Re-review the 6 edges (last reviewed 2026-10-09, interval 90 days, so due 2027-01-07): remove an edge or record why it stays. Do not add a facade without a real second consumer.
- [ ] The architecture view in `docs/architecture.md` shows the review metadata.

## Verification gates

cargo fmt --check, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace, scripts/check-crate-deps.sh, git diff --check (or `scripts/check.sh`).
