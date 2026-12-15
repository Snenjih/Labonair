# R10-001 — Ciel design system: view sweep and visual check

Status: open
Owner crate: `labonair-ui-kit`, `labonair-theme-tokens`, feature view crates

## Goal

Tokens, built-in light/dark themes, translucency setting and ui-kit primitives are implemented and documented in `docs/design-system.md`. What is left is moving feature views off hand-rolled values and checking light theme visually. The sweep list below dates from 2026-11 and was not re-verified against the code; confirm each item before working on it.

## Open acceptance items

- [ ] Native check of light theme, Settings and Component Gallery (`cargo check -p labonair --features gallery`).
- [ ] Sweep leftovers: fixed-px radii/heights in feature views, SFTP/drag accent highlights, doubled dialog padding in owners that add their own on top of the 24 px `dialog_surface` padding, `Switch`/slider restyle, typography line-height 1.4. (A fixed 30% modal scrim was also listed; `Palette::scrim` now exists, so check whether it is already fixed.)

## Verification gates

cargo fmt --check, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace, scripts/check-crate-deps.sh, git diff --check (or `scripts/check.sh`).
