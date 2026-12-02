# 0030: Terminal cursor force style and user font fallbacks

## Status

Accepted. Extends [0017](0017-unified-typography-pipeline.md) (adds a terminal-only input to the typography resolver; no decision of 0017 changes). Relates to [0009](0009-detached-session-host.md).

## Context

Two WP1 settings of the [power-user platform spec](../../SPEC-power-user-platform-2026-12-02.md) need a decision on where they take effect:

- **Cursor style.** Programs change the cursor shape and blinking with DECSCUSR and private mode 12. The user's `terminalCursorStyle` and `terminalCursorBlink` are overwritten until the program resets them, and users have no way to keep their choice.
- **Glyph fallbacks.** The terminal's glyph fallbacks are built in (`FontRole::glyph_fallbacks`). Users who need symbol or icon fonts (for example a Nerd Font) cannot add one ahead of the built-in list.

`alacritty_terminal` 0.24 keeps the program's requested cursor style in a private field with no public setter. The detached host daemon runs a shadow emulator that only produces escape-sequence snapshots; the app-side emulator of each pane is the render source.

## Decision

1. **`terminal.terminalCursorForceStyle`** (bool, default `false`). When `true`, `TerminalEmulator::render` shows the configured shape and blinking (`EmulatorConfig::default_cursor_style`, set by `terminalCursorStyle` and `terminalCursorBlink`) instead of the program's request. A hidden cursor (DECTCEM off) stays hidden. The emulator still records the program's request, so the state is unchanged for snapshots and terminal reports; turning the setting off shows the request again. The flag travels in `EmulatorConfig` (live: `apply_config`) and `SessionOptions` (new sessions).
2. **Detached sessions.** Detached panes render through the app-side emulator built from `SessionOptions::emulator_config()`, so the setting applies there with no host protocol change. The daemon's shadow emulator does not change. Sessions reattached after an app restart and SSH panes receive the current emulator configuration (cursor, scrollback, word separators) when they are created; a reattached session keeps at least the host's and the engine's default scrollback depth until the next settings change, so the replayed history is not cut.
3. **`terminal.terminalFontFallbacks`** (string array, default `[]`). The workspace bridge (`labonair-theme-ui`) passes the normalized list as `FontInput::fallbacks` for the terminal role only. `labonair-theme-tokens::typography::resolve` orders the terminal glyph fallbacks as: chosen family, then the user's installed fallbacks in configured order, then the other installed families of a CSS stack, then the built-in `glyph_fallbacks`. Names are matched like families (case-insensitive, generics and legacy aliases mapped). Names that are not installed are skipped and listed in `FontSpec::missing_fallbacks`; the Settings row marks them from that list. UI and editor roles get an empty list and keep their built-in chain.
4. **Dependency direction.** `theme-tokens` stays a foundation crate: it receives the list as data from `theme-ui`; it does not read settings. No new crate edges.
5. **Settings UI.** The fallback list is a new `FieldControl::FontFamilyList`: rows with move and remove buttons, and an "Add font" select over the system font list (the same font catalog the Font row uses). It is built only from existing UI-kit components.
6. **Project scope.** Both keys stay user-only. The whole `terminal` group is outside `PROJECT_SETTINGS_WHITELIST` (`docs/settings.md`); a repository file must not change a user's cursor or typeface.

## Consequences

- Both keys default to today's behaviour: with the defaults nothing changes on screen.
- `FontInput` and `FontSpec` gain fields (`fallbacks`, `missing_fallbacks`). All construction sites are in `theme-tokens` and `theme-ui`.
- The cursor override is a render-time choice in the emulator. A future feature that reads the emulator's cursor state directly (not through `render`) must apply the same rule.
- SSH panes and reattached detached panes now start with the configured cursor style, blinking and scrollback instead of the engine defaults. A settings change applies the configured scrollback depth to every open pane, which can shorten the replayed history of a reattached session.
- Visual behaviour (cursor shape on screen, fallback glyph rendering) is not verified in a running window; the tests cover the emulator state and the resolver order.
