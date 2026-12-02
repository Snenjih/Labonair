<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 Snenjih -->

# R14-004: Power-user platform WP3, key modes and sequence hints

## Status

`🟢 Done` (gate-tested; visual check open on headless Linux). Work package WP3
of [`SPEC-power-user-platform-2026-12-02.md`](../../../SPEC-power-user-platform-2026-12-02.md);
decision in [ADR 0033](../../adr/0033-key-modes-in-keymap-file.md).

## Owner

Keymap: `labonair-keymap` (format, merge, validation, management view model) and
`labonair-keymap-ui` (mode runtime, status item, chord hints, editor). The shell
converts bindings to GPUI actions and places the views.

## Scope

- In: key modes in `keymap.json`, the three mode actions, status item,
  `workspace.showKeySequenceHints`, read-only mode list in the keymap editor.
- Out: typed command arguments (WP4), editing modes in the keymap editor, mode
  actions in the command palette, shipped default modes.

## Dependencies

New edge: `labonair-keymap-ui` to `labonair-panel` (status item contract),
recorded in `scripts/crate-graph.toml`.

## Persistence and migration

Additive `keymap.json` keys (`mode`, `exclusive`); no migration. New user-only
setting `workspace.showKeySequenceHints` (default `true`).

## Acceptance criteria

- [x] Parser, merge and conflict tests.
- [x] Headless dispatch tests: precedence, exclusive swallowing, Escape, `once`,
      chords, reload; input reaches the view outside modes.
- [x] Documented resize-mode example, validated by a test.
- [x] `cargo fmt`, clippy with `-D warnings`, focused tests, crate-graph check.
- [ ] Visual check of status item, hint overlay and editor list in a running
      window; the shell wiring has no automated end-to-end test.
