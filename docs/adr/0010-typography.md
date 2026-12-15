# ADR 0010: Unified typography pipeline

## Status

Accepted

## Context

UI, editor and terminal fonts need the same settings, one resolution path and one place that turns settings into theme state. GPUI resolves exactly one family name per font and its macOS text system selects faces, not variation axes, so CSS stacks and variable fonts do not work as written.

## Decision

1. **One setting set per role.** The roles are `Ui`, `Editor` and `Terminal`. Each has the same five fields in the area that owns it: `<role>FontFamily`, `<role>FontSize`, `<role>FontWeight`, `<role>LineHeight`, `<role>FontLigatures` (`appFont*` / `appLineHeight` in `appearance`, `editor*` in `editor`, `terminal*` in `terminal`). Only defaults and bounds differ. `fontSmoothing` is one global rasterization setting.
2. **Weight is numeric (100-900)** for every role.
3. **Typography is not part of a color theme.** `Typography { ui, editor, terminal }` of resolved `FontSpec` lives in `labonair-theme-tokens` and is carried by `ThemeMetrics`.
4. **One resolver.** `labonair-theme-tokens::typography::resolve` parses a CSS-style stack, picks the first installed family and falls back to the role's bundled family, never to a GPUI fallback. Role limits are clamped here and nowhere else. `labonair-theme::FontCatalog` (installed plus bundled families, case-insensitive) is the single availability source and feeds the Settings font picker. A font that is not installed is reported (`FontResolution::fell_back`) and shown on the Settings font row.
5. **One bridge.** `labonair-theme-ui::install_settings_bridge` installs a single `SettingsStore` observer that re-derives the whole `ThemeStore` state (color mode, typography, metrics, active theme and variant, icon theme, editor syntax theme, window material). Writers only write settings; none syncs the theme itself.
6. **One consumer API.** `ThemeStore::font(role)`, `font_size(role)`, `line_height(role)` and `line_height_px(role, size)`. Views never read font settings directly and never strip families themselves; the editor's session zoom is a local size override on top of `font_size(Editor)`.
7. **Every window has a themed root.** `labonair_ui_kit::themed_root` applies the UI font, size and line height; the shell, the Settings window, the Gallery and any new window use it. GPUI's rem size stays at its default.
8. **Bundled UI font.** Inter ships as static Regular/Medium/SemiBold/Bold plus Italic/BoldItalic faces (family `Inter`) under `crates/theme/assets/fonts`. Defaults are plain family names with a monospace/system fallback list kept in code.
9. **Type scale.** Feature crates size text with `labonair_ui_kit::ui_text(cx, px_at_13)` (scaled by `appFontSize / 13`) and code-like text with `code_font(cx)`, not `text_size(px(..))` literals, rem text utilities or `font_family("monospace")`. `crates/shell/tests/typography_guard.rs` fails on such uses outside the UI kit.
10. **Terminal-only inputs.** `terminal.terminalFontFallbacks` is passed as `FontInput::fallbacks` for the terminal role only.

## Consequences

- Terminal grid size and editor metrics follow the resolved spec on the next frame after any settings change, from any writer.
- Themes cannot carry font families.
- `labonair-ui-kit` stays free of product modules; `labonair-theme-tokens` reads no settings.
