# 0017: Unified typography pipeline

## Status

Accepted

## Context

Typography was implemented three times, with different settings and different resolution paths:

- **UI** had family and size only; **editor** had family, size, weight and line height; **terminal** had family, size, weight (a `normal|medium|bold` enum) and line height. Ligatures were a hard-coded theme token with no setting.
- The shipped defaults were CSS stacks (`"Inter Variable", sans-serif`). GPUI resolves exactly one family name, so a stack matches nothing and `TextSystem::resolve_font` silently fell through to its own fallback list, whose first entry (`.ZedMono`) is Lilex. The editor stripped the stack in two render paths with its own helper; UI and terminal did not, so the default UI rendered in a monospace font.
- Settings reached the `ThemeStore` through four hand-wired paths: the Settings window called `apply_prefs_to_theme` after its own writes, a shell observer called only `apply_theme_metrics`, the onboarding step carried an `apply_appearance` callback, and the editor/terminal read their own copies. Changes made any other way (terminal zoom commands, editing `settings.json`, project settings) never reached fonts or the colour mode.
- Family/size lived twice in the store (`Typography.app_font_*` and `ThemeMetrics.ui_font_*`); the editor took its size from `EditorSettings` and its family from the theme.
- The bundled Inter was a variable font. GPUI's macOS text system selects faces, not variation axes, so every UI weight rendered as Regular.
- Only `AppShell` set the root font. The Settings window, the Component Gallery and any later window rendered in the platform default font.
- Views hard-coded `font_family("monospace")` (not a real family in GPUI) and ~170 `text_size(px(..))` literals that ignore the UI font size.

## Decision

1. **One setting set per role.** The roles are `Ui`, `Editor` and `Terminal`. Each has the same five persisted fields with the same semantics, in the area that owns the role: `<role>FontFamily`, `<role>FontSize`, `<role>FontWeight`, `<role>LineHeight`, `<role>FontLigatures` (`appFont*`/`appLineHeight` in `appearance`, `editor*` in `editor`, `terminal*` in `terminal`). Only defaults and bounds differ per role. `fontSmoothing` stays one global rasterisation setting because the glyph atlas is shared.
2. **Weight is numeric (100–900)** for every role. The legacy `terminalFontWeight` strings (`normal|medium|bold`) are still read and rewritten as numbers.
3. **Typography is not part of a colour theme.** `Typography { ui, editor, terminal }` of resolved `FontSpec { family, fallbacks, size, weight, line_height, ligatures }` lives in `labonair-theme-tokens` and is carried by `ThemeMetrics` (single copy, also visible through the `ActiveTheme` global). `Theme.typography`, `FontOverrides`, `MonoFontWeight` and `ThemeMetrics.ui_font_*` are removed.
4. **One resolver.** `labonair-theme-tokens::typography` parses a CSS-style stack into ordered families, picks the first installed one, and falls back to the role's bundled family (never to a GPUI fallback). Role limits (size range, line-height range, weight range) are clamped here and nowhere else. `labonair-theme::FontCatalog` (installed + bundled family names, case-insensitive) is the single availability source and also feeds the Settings font picker; the separate `fontdb` scan is removed.
5. **One bridge.** `labonair-theme-ui` installs a single `SettingsStore` observer (`install_settings_bridge`) that re-derives the whole `ThemeStore` state — colour mode, typography, metrics, active theme/variant, icon theme, editor syntax theme, native window material. `apply_prefs_to_theme` stays as the idempotent body of that observer. Writers (Settings window, command palette, file watcher, project settings, onboarding) only write settings; no writer syncs the theme itself. The onboarding `apply_appearance` callback and `SettingsView::sync_theme_from_prefs` are removed.
6. **One consumer API.** `ThemeStore::font(role)`, `font_size(role)`, `line_height(role)` (multiplier) and `line_height_px(role, size)`. The legacy `ui_font()/buffer_font()/terminal_font()` and size accessors delegate. Views never read font settings directly and never strip families themselves; the editor's session-only zoom override stays a local size override on top of `font_size(Editor)`.
7. **Every window has a themed root.** `labonair-ui-kit::themed_root` applies the UI font, size and line height from the store; `AppShell`, the Settings window, the Gallery and any new window use it. GPUI's rem size is left at its default (16): rem-based utilities stay unscaled and no window-wide spacing changes with the font size.
8. **Bundled faces.** Inter ships as static Regular/Medium/SemiBold/Bold + Italic/BoldItalic instances (family `Inter`, instanced from Inter Variable at `opsz=14`; OFL permits this and Inter has no reserved font name), replacing the variable files. The legacy family name `Inter Variable` is an alias for `Inter` in the resolver (removal: once no shipped default or migration writes it; the only remaining source is user files written by older builds). Defaults are plain family names with a monospace/system fallback list kept in code, not in the persisted string.
9. **Type scale.** Feature crates size text through `labonair_ui_kit::ui_text(cx, px_at_13)` (or `Palette::text`), which multiplies by `appFontSize / 13`, instead of `text_size(px(..))` literals or the rem utilities (`text_xs`…). Code-like text uses `labonair_ui_kit::code_font(cx)` (the editor typography). ui-kit primitives keep their own `* ui_font_scale` convention. A guard test (`crates/shell/tests/typography_guard.rs`) fails on new literals, rem text utilities and `font_family("monospace"|"mono")` outside the ui-kit.

## Consequences

- Persisted format: three new field pairs/triples per area (additive, all `Option`), `terminalFontWeight` and `editorFontWeight` now share one numeric type. Existing files keep working; no file migration is required. `default.json` defaults change from CSS stacks to plain names (`Inter`, `JetBrains Mono`); stacks typed by users keep working through the resolver.
- A font that is not installed is reported by the resolver (`FontResolution::fell_back`) and shown on the Settings font row instead of silently changing the typeface.
- Themes can no longer carry font families. This was never wired (no theme format field), so nothing is lost.
- Terminal grid size and editor metrics follow the resolved spec on the next frame after any settings change, from any writer.
- `labonair-theme` loses `fontdb`; `labonair-ui-kit` stays free of product modules.
- Not verified in a running window at the time of writing; see the task notes for the visual check.
