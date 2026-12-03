# R14-002: Power-user platform WP1, settings priority 1

## Status

`🟢 Done` (visual and macOS verification open) — work package WP1 of
[`SPEC-power-user-platform-2026-12-02.md`](../../../SPEC-power-user-platform-2026-12-02.md).
WP1.1–WP1.9 are implemented: padding, minimum contrast, cursor force style and
font fallbacks (ADR 0030), pane behaviour, program notifications (ADR 0031),
and agent status alerts with alert volume (ADR 0032).

## Owner

- Module: Settings (`labonair-settings*`) for the values; the consumers are
  `labonair-terminal-core` (cursor), `labonair-theme-tokens` and
  `labonair-theme-ui` (terminal typography), and the Workspace for the wiring
  of settings into panes. The rest of WP1 is listed in the spec's WP1 table.
- Capability-matrix row: [`../../modules.md`](../../modules.md).
- Composition entry point: `labonair_theme_ui::install_settings_bridge` (font
  fallbacks) and `labonair_workspace::Workspace::reapply_terminal_settings`
  (cursor force style).

## Goal

Every WP1 setting follows the recipe in `docs/settings.md` and the spec's
section 4.1: a typed default, a `default.json` entry, an accessor, a Settings
row, a consumer with live reload, tests and documentation. The two rows that are
done here show the pattern for the others.

## Scope

- In scope (done): `terminal.terminalCursorForceStyle` and
  `terminal.terminalFontFallbacks` across `settings-content`, `settings`,
  `settings-ui`, `theme-tokens`, `theme-ui`, `terminal-core` and `workspace`.
- In scope (done): `terminal.terminalPaddingX`/`terminalPaddingY` (workspace
  frame insets) and `terminal.terminalMinimumContrast` (contrast math in
  `theme-tokens`, applied by the Workspace terminal renderer); SSH and
  reattached detached panes take the terminal configuration at creation.
- In scope (done): `workspace.focusFollowsMouse` and
  `workspace.autobalanceSplits` (Workspace consumers; ui-kit popup presence
  query; no persistence format change; user scope).
- In scope (done): `terminal.terminalNotifications`,
  `terminal.agentStatusAlerts` and `terminal.agentAlertVolume` (Workspace
  consumer; sound and Dock badge adapters in `labonair-notifications`).
- Out of scope: visual verification in a running window (headless machine, not
  claimed).

## Contracts and ownership

- Public domain values: `labonair_settings::TerminalSettings::{cursor_force_style, font_fallbacks}`;
  `labonair_terminal::EmulatorConfig::force_cursor_style`,
  `SessionOptions::cursor_force_style`;
  `labonair_theme_tokens::{FontInput::fallbacks, FontSpec::missing_fallbacks}`.
  WP1.1/WP1.5: `TerminalSettings::{padding_x, padding_y, minimum_contrast}`;
  `labonair_theme_tokens::ensure_contrast`.
- Service traits or typed events: None.
- Registry contributions: None.
- UI surface: Settings › Terminal › Font (fallback list) and Cursor (force
  style). `FieldControl::FontFamilyList` is the new row kind.
- Shared UI-kit components: `select_trigger`, `select_trigger_disabled`,
  `icon_button_builder`, `h_stack`, `v_stack`, `switch`.

## Dependencies

- Existing edges removed: None.
- New edges: None. `theme-tokens` receives the fallback list as data from
  `theme-ui`; it does not read settings.
- Dependency verifier change: None.

## Persistence and migration

- Settings: `terminalCursorForceStyle` (bool, `false`, user scope, live);
  `terminalFontFallbacks` (string array, `[]`, user scope, live). Both are
  additive; the v1 migrator writes `None` for both (no v1 equivalent).
- Storage: None.
- WP1.1/WP1.5 add `terminalPaddingX`, `terminalPaddingY` (integer, `-1`) and
  `terminalMinimumContrast` (float, `1.0`), all additive, user scope, live; the
  v1 migrator writes `None`.
- Compatibility: None.

## User-visible behaviour

- Canonical entry point: Settings › Terminal › Cursor › "Force cursor style";
  Settings › Terminal › Font › "Fallback fonts".
- Notifications: None. A family that is not installed is shown in the row, not
  reported as an error.
- Inline errors/toasts: None.

## Implementation plan

1. Settings value model (defaults, `default.json`, accessors) → verify:
   `defaults_matches_shipped_default_json`, accessor and normalization tests.
2. Consumers: emulator render override and `SessionOptions` flag; resolver
   fallbacks and the bridge → verify: engine tests (forced, unforced, live
   switch) and resolver tests (order, skipping, reporting).
3. Settings rows (`FieldControl::FontFamilyList`, `pages.rs` placement) →
   verify: schema test (typed set, wrong types rejected), list-value test.
4. Documentation (ADR 0030, `docs/settings.md`) → verify: `git diff --check`.

## Acceptance criteria

- [x] WP1.4 and WP1.6: each key has a default, validation, live reload, a
      Settings row and tests (see the progress file).
- [x] `docs/settings.md` and ADR 0030 are updated for the two done keys.
- [x] Project-scope decision recorded (user-only, `terminal` group).
- [x] WP1.1 and WP1.5: default, validation, live reload, Settings row, tests
      and `docs/settings.md`.
- [x] WP1.2 and WP1.3: default, live reload, Settings row, tests and docs.
- [x] WP1.7: default, live reload, Settings row, tests and docs (ADR 0031).
- [x] WP1.8 and WP1.9: default, validation, live reload, Settings rows, tests
      and docs (ADR 0032).
- [ ] macOS build and behaviour of the sound and Dock badge adapters (open).
- [ ] Visual verification of the Settings rows and of the cursor and fallback
      glyphs in a running native window (open: headless Linux machine).
- [x] Focused tests pass.
- [x] `scripts/check.sh` passes on the final tree (2193 passed, 0 failed, 26
      ignored).
- [x] `git diff --check` passes.

## Notes and follow-ups

- The cursor override is applied in `TerminalEmulator::render`; the program's
  requests are still recorded. See ADR 0030.
- SSH panes and reattached detached panes apply `terminal_emulator_config` at
  creation; reattached ones keep a scrollback floor (see ADR 0030).
- `scripts/check.sh` above predates WP1.8/WP1.9.
- Remove `agentIntegrationNotify` per the condition in ADR 0032.
