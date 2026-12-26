# Design System

Related: [`architecture.md`](architecture.md), [`modules.md`](modules.md), [`settings.md`](settings.md).

Labonair adopts **Ciel's design system** (clean-room: measured values and rules, no source copied): calm, dense, precise, fast. Surfaces separate by **fill contrast**, not borders and shadows, except in the comfortable pane layout, where the [floating layer](#floating-layer) lifts panes and docks off a gradient canvas. Labonair owns its implementation, tokens, and identity.

## Core rules

- **Two surface levels.** Chrome (`surface.toolbar/title_bar/status_bar`, `sidebar.background`) holds titlebar, statusbar, and docks; the main area is `core.background`. Inside it, separate by spacing and at most a `core.card`/`core.muted` fill; never border *and* shadow together, never a card in a card.
- **Elevation comes only from shadow tiers.** Menus, dropdowns, popovers, tooltips: 1 px `border.variant` hairline + `popover` tier. Dialogs and the command palette: 1 px `border.strong` hairline + `modal` tier. Panes and docks (comfortable layout): `pane`. No view invents a shadow.
- **One active state.** Selected/active rows, tabs, nav items, and toggles use `surface.sunken` plus a semibold label; hover is `core.accent`. No accent tint, side stripe, or underline. The blue `core.primary` is for links, toggled markers, and genuine "changed" highlights.
- **The primary action is neutral.** `ButtonVariant::Action` uses `surface.action` (dark in light themes, light in dark), once per view.
- **Every button has chrome** (fill or outline) except breadcrumb-style navigation text; icon-only buttons may be ghost.

## Token ownership

All colors, spacing, radii, typography, shadows, focus states, and semantic status colors come from the theme/design-token layer (`labonair-theme-tokens`, `labonair-theme`; the ui-kit reads them through `Palette`). Feature crates consume semantic roles (surface, text, focus, selected, danger, spacing), never a feature-specific value such as `host-row-blue`. A view may not introduce a global color, spacing, radius, typography, shadow, or state value inline; if a new value is genuinely needed, extend the token source first and record the reason in the owning task. Color-theme and icon-theme registries supply the active values; feature views do not select or persist themes.

### Ciel token map

| Ciel token | Labonair token |
|---|---|
| `--surface` | `core.background`, `core.popover` |
| `--surface-chrome` | `surface.toolbar/title_bar/status_bar`, `sidebar.background` |
| `--surface-muted` | `core.card`, `core.muted`, `core.secondary` |
| `--surface-hover` | `core.accent` |
| `--surface-hover-strong` | `surface.hover_strong` |
| `--surface-sunken` (selected) | `surface.sunken` |
| `--line`, `--line-strong`, `--line-subtle` | `core.border`, `border.strong`, `border.subtle` |
| `--input` / `--field-bg` / `--field-ring` | `core.input` / `Palette::field_bg` / `border.focused` |
| `--accent` | `core.primary` |
| `--action-surface` family | `surface.action`, `action_foreground`, `action_hover`, `action_active` |
| `--radius-sm/md/lg/xl/3xl/bubble/modal` | `RadiusScale` `sm/md/lg/xl/xl2/xl3/xl4` = 4/8/12/14/20/22/30 (window radius fixed 12) |
| `--dur-fast/base/slow` | `Animation` 120/160/200 ms |
| canvas gradient, cards, tab track, hover/pressed | `float.*` (`FloatColors`) |
| `--shadow-*` | `Shadows` tiers `row/pane/popover/modal` |

Built-in themes are `Theme::light()` and `Theme::dark()`; the embedded `labonair.json` is regenerated from them (`REGEN_BUILTIN_THEME=1 cargo test -p labonair-theme builtin_json`). The default palette: flat canvas (`#181818` dark, `#f5f5f5` light), gold `#e6b450` as `primary` and focus ring, and explicit `syntax.*`, `editor.*` and `scrollbar.*` tokens. A theme that omits those three groups derives them from its own UI colors.

### Typography

Typography is one pipeline for three roles (ADR 0010): **UI**, **editor**, **terminal**. Every role has the same five settings — family, size, weight (100–900), line height, ligatures — persisted as `appFont*`/`appLineHeight` (`appearance`), `editor*` (`editor`) and `terminal*` (`terminal`), shown in the same order in Settings › Appearance › Typography, Editor › Font and Terminal › Font. Only defaults and bounds differ:

| Role | Default family | Size | Line height | Size bounds (resolver) |
|---|---|---:|---:|---|
| UI chrome | `Inter` (static Regular/Medium/SemiBold/Bold + italics) | 13 | 1.6 | 8–32 |
| Editor | `JetBrains Mono` | 13 | 1.55 | 6–72 |
| Terminal | `JetBrains Mono` | 14 | 1.05 | 6–72 |

- A family is a name or a CSS-style list (`"Fira Code", Menlo, monospace`). `labonair-theme-tokens::typography::resolve` takes the first installed family (checked against `labonair-theme::FontCatalog`), appends the rest as glyph fallbacks, and falls back to the role's bundled family — never to GPUI's own fallback list. A configured family that is not installed is shown as "not installed" on its Settings row.
- The resolved `Typography` lives in `ThemeMetrics` (single copy). Views read `ThemeStore::font(role)`, `font_size(role)`, `line_height_px(role, size)`; they never read font settings or strip families themselves. Terminal bold cells use `terminal_bold_font()` (weight ≥ 700).
- Every window root starts from `labonair_ui_kit::themed_root` (UI font, size, line height). Explicit text sizes use `labonair_ui_kit::ui_text(cx, px_at_13)` / `Palette::text`, scaled by `appFontSize / 13`; code-like text in chrome uses `labonair_ui_kit::code_font(cx)`. No `text_size(px(..))` literals, rem text utilities or `font_family("monospace")` outside the ui-kit (guard: `crates/shell/tests/typography_guard.rs`).
- Text smoothing is the single global `appearance.fontSmoothing` setting (`system | none | light | medium | strong`) because the glyph atlas is shared; it is applied by `labonair-theme-ui` with the rest of the bridge.
- Inter is shipped as static instances because GPUI's text system selects faces, not variable-font axes.

## Translucent material

By default every surface is opaque (`WindowBackgroundAppearance::Opaque`). `appearance.translucentSurfaces` (Settings › Appearance › Interface › Interface style, Classic/Glassy tiles, default Classic) switches the main and Settings windows to GPUI's blurred material and paints surfaces with `labonair-theme-tokens::VibrancyLayer` opacities; it applies live to every open window (`labonair_theme_ui::window_background`). `appearance.glassTransparency` (0-100, default 30) scales how far Glassy fills sit below opaque (the table below is the default level; nothing drops under 0.2, dividers never change) and `appearance.glassBlur` (0-100, default 40, macOS) sets the blur strength.

| Surface role | Glassy | Image + Classic | Image + Glassy | Use |
|---|---:|---:|---:|---|
| Canvas | 0.92 | 0.78 | 0.60 | Workspace, editor, Settings content background |
| Toolbar | 0.82 | 0.78 | 0.60 | Titlebar and statusbar chrome |
| Sidebar | 0.86 | 0.78 | 0.60 | Navigation rails and docks |
| Terminal | 0.92 | 0.74 | 0.55 | Terminal surface fill (its own opacity setting still applies) |
| Card | 0.94 | 0.86 | 0.74 | Raised panels and contained surfaces |
| Control | 0.94 | 0.88 | 0.80 | Input surfaces |
| Popover | 0.97 | 0.97 | 0.94 | Menus, dropdowns, floating cards |
| Divider | 0.56 | 0.56 | 0.50 | Structural borders and hairlines |

While a background image covers the window the shell sets `ThemeMetrics::background_active`, and `SurfaceMaterial` (`Opaque`, `Glassy`, `ImageClassic`, `ImageGlassy`) selects the column. The image layer is the first child of the shell root, beneath all chrome. Image opacity is the slider mapped through `slider^0.6` (default 30 % renders about 0.49); tint opacity is clamped when the tint has too little contrast against the UI foreground. Popovers stay near opaque so menus read on any image.

`VibrancyLayer::resolve(color, material)` is the only entry point (a `bool` converts to `Opaque`/`Glassy`); with an opaque material it returns the theme color untouched. Read the material through `UiTheme::surface_material()` / `ThemeStore::surface_material()`, never from `translucent_surfaces` alone. Keep the `gpui-component::Root` clear only while Glassy; Classic (with or without image) paints `core.background` there, under the image layer. Surfaces with their own opaque renderer (terminal cell backgrounds) must consult `ThemeStore::terminal_background()` or the material to stay translucent while an image shows.

In the comfortable layout the canvas and every card on it are two stacked translucent layers; each uses `VibrancyLayer::stacked_opacity_in` / `resolve_stacked` (`1 - (1 - a)^2` equals the role's single-layer opacity), so a card over the canvas is as glassy as a flat Compact surface. Using the full opacity on both compounds to near-opaque and hides the glass.

## Floating layer

The comfortable pane layout (`appearance.paneLayout = comfortable`, default; "Cards" in the UI, `compact` is "Flush") paints the window as a **canvas with cards on it**; `compact` keeps flat, opaque chrome. Five tokenized parts:

1. **Canvas.** `ui-kit::canvas_backdrop` is the first child of the shell root: a vertical gradient `float.canvas_top` → `canvas_mid` (first 38 %) → `canvas_low` (next 32 %) → `canvas_bottom` (last 30 %), plus a horizontal `float.canvas_tint` wash over the right 65 %. In Glassy/image materials every stop's alpha scales with the `Canvas` opacity.
2. **Cards.** A pane (`pane_frame`) and a dock are cards: `radius.lg` corners, a 1 px rim (`float.pane_border`), a surface fill chosen by the pane kind (terminal: `terminal.background`; editor: `background`; others: `float.pane` / `pane_focused`; docks keep `sidebar`), and the `pane` shadow; rim and shadow do not change with focus. Cards sit `PANE_GAP` = 8 px apart and 8 px from the window edge (a dock has the margin on its outer sides; the pane area supplies the inner one). The fill covers bar, padding and content; a terminal body paints no base fill of its own.
3. **Transparent chrome.** Titlebar and statusbar draw no fill or divider, so the canvas shows through. Titlebar tabs use a transparent row; only the selected tab gets a `float.tab_active` fill.
4. **Neutral state overlays.** Borderless controls hover to `float.hover` and press to `float.pressed` (alpha black on light, white on dark). Icon-only buttons are soft squares (`edge / 2.6` radius).
5. **Focus is opt-in.** The only focus outline is `appearance.paneHighlight` (optionally on a tab's single pane); its colour is a fixed hex or the theme's `core.primary`. The unfocused bar keeps its title at 72 % opacity. Dividers show a 3x36 px grip pill (`muted` at 60 %) while hovered instead of tinting the gap.

**Panels follow the layout through `Palette`.** `Palette::pane_layout` (`is_framed`, `dock_surface`, `flush_fill`) is the only way a dock panel learns the interface style; panels never read `metrics().pane_layout` (guard R33). Cards: a panel paints no root fill, list rows are rounded `radius.md` and inset 4 px, inline forms are inset bordered blocks, secondary buttons are `Outlined`. Flush: the panel paints its `sidebar` fill, rows are square and edge to edge, inline forms and the commit message are full-width sections with hairlines, secondary buttons are `Subtle`. The Source Control panel measures its own width (`WidthClass`: below 260 px icons only, 260 to 360 px regular, from 360 px wide) and drops, in order: ref chip and diff stat, short hash, directory path, button labels.

### Shadow tiers

All shadows are `Theme::shadows` tiers, read through `Palette` helpers (`row_shadow`, `pane_shadow(focused)`, `popover_shadow`, `modal_shadow`). Each tier is a tight contact layer plus a wide soft ambient layer; a card's ambient layer uses negative spread so it never leaks past the edge. Light themes tint toward the canvas (`60, 40, 50`); dark themes use black.

| Tier | Layers (`x y blur spread`) | Alpha light / dark | Used by |
|---|---|---:|---|
| `row` | `0 1 2 0`, `0 2 8 0` | .07 / .25 | sticky diff header |
| `pane` | `0 1 2 0`, `0 6 22 -2` | .07 / .25 | unfocused pane, dock |
| `popover` | `0 1 2 0`, `0 8 24 0` | .12 / .40 | menus, dropdowns, tooltips, toasts, editor popovers |
| `modal` | `0 2 6 0`, `0 18 48 -4` | .12 / .40 | dialogs, command palette |

### Theming the floating layer

Every value is a token a theme can replace.

- **Colors:** a variant's `colors` map gains `canvas.top|mid|low|bottom|tint`, `pane.background`, `pane.background_focused`, `pane.border`, `tabs.active`, `state.hover`, `state.pressed` (see `COLOR_TOKENS`). Omitted `pane.*` tokens follow the theme's own `background` and `border`; other omitted tokens inherit the built-in default of the same appearance.
- **Shadows:** a `shadows` map from tier name (`row`, `pane`, `popover`, `modal`) to up to three `{ "x", "y", "blur", "spread", "color" }` layers. Omitted tier inherits; an empty list removes the shadow; unknown tiers and bad colors are skipped with a warning.
- **Flat look:** set the four canvas stops to one color, `canvas.tint` transparent, and every shadow tier to `[]`; `paneLayout = compact` switches the layer off entirely.

```json
{ "name": "Paper", "themes": [
  { "name": "Paper Light", "appearance": "light",
    "colors": { "canvas.top": "#f4f1ea", "canvas.mid": "#f4f1ea",
                "canvas.low": "#f4f1ea", "canvas.bottom": "#f4f1ea",
                "canvas.tint": "#00000000" },
    "shadows": { "pane": [{ "y": 1, "blur": 3, "color": "#00000014" }] } },
  { "name": "Paper Dark", "appearance": "dark" } ] }
```

Known limit: GPUI has no CSS transitions, so hover and focus switch instantly.

## UI-kit requirement

These must come from `labonair-ui-kit`: buttons and icon buttons; text, search, and multiline text-area fields; search clear actions; lists and list rows; dropdowns, menus, context menus; popovers and dialogs; tabs; continuous sliders; badges, indicators, disclosure rows, tooltips, keyboard hints; dividers, scroll containers, and empty/loading states. Feature modules compose these and provide domain content; they may not create local variants with different padding, colors, hover, or typography without extending the shared component. Exceptions need a documented reason, a composition of existing tokens, an owner, and a follow-up decision on whether the pattern belongs in the kit; one-off local styling is not an exception.

**Dialogs.** Confirmations of destructive or consequential actions use `confirm_dialog` ([ADR 0016](adr/0016-confirmation-dialog.md)); other centered modals use `modal_overlay`; owner-rendered contents use `dialog_surface` (fixed scrim, centered placement, card colors, border, radius, spacing, shadow). Owners keep content, focus entry/return, dismissal, validation, and action order. A dialog beside a trigger or at a viewport edge uses `dialog_surface` inside its owner-provided positioner, not another card style.

### Buttons

- **Sizes** (logical px at the reference font size; scale with UI font and density): `None` 16 (inline), `Xxs` 20 (dense status bar), `Xs` 24, `Default` 28 (minimum click target), `Sm` 32, `Lg` 36 (standard form button). Labels: 11 px (`Xxs`), 12 (`Xs`), 13 (`Default`/`Sm`), 14 (`Lg`), medium weight. Corners use the `md` radius (8). Controls in one row share one height.
- **Variants:** default is `Subtle` (ghost); `Filled`, `Outlined`, `OutlinedGhost`, `TintedError` (destructive), neutral `Action` primary, `Link`, `Transparent` (muted text actions), and `Info` (muted readout with neutral hover; pair with `Xxs` in the status bar) are explicit choices. Do not restyle a kit button's colors, radius, or hover at the call site; pick a variant.
- **States:** enabled controls define hover, pressed, and visible focus. Disabled controls keep their geometry, lose their Tab stop, and use the disabled foreground. Render an unavailable action with `button_disabled` (no hover paint, pointer affordance, or handler).
- **One family:** `button` for text and `icon_button_builder` for anything with a glyph; there is no separate toggle (use `.selected(bool)`). The builder supports wide and square geometry, an optional `.label(..)` (always wide), caller-owned selected/disabled state, an alternate selected glyph, a status indicator (optionally bordered to stay distinct), opacity, an independently sized glyph (still font/density scaled), and a tooltip; icon-only actions need a short tooltip label.
- **Back / forward:** `NavPill` is the capsule with two round hit targets (32 px high, 28 px circles). A `NavStep` without a handler is dimmed and inert. Hovering an available side lights its circle and chevron and hides the divider; in an inactive window the capsule is a flat muted fill without a border.
- **Focus and active styles** set surfaces and borders only, never text properties (lint R25).
- **Zones pick one size:** title bar and tab strip 28 (`Icon`/`Default`), panel headers 24 (`IconXs`/`Xs`), status bar 20 (`IconXxs`/`Xxs`). Ghost icon-only buttons rest in the muted foreground and use the foreground when selected; hover is always the `accent` fill.
- `crates/shell/tests/shared_controls.rs` fails when a file outside the kit adds its own `.hover(..)` style; list rows, resize grips, and scrollbar thumbs are the reviewed exceptions.

### Fields, selects, menus

- Text-field frames: compact 28 px and standard 36 px, `md` radius, `input` border, `field_bg` fill, no hover chrome, `field_ring` border on focus; select triggers 32 px; standard settings text inputs 256 px minimum width. The kit owns padding, border, radius, fill, and focus.
- Menus: 28 px rows, `lg` radius, hairline, popover shadow; group labels uppercase 12 px semibold. Geometry scales with UI font size and density (`Palette::control_space`).
- Select, text-field surface, checkbox, segmented control, and numeric field each have real disabled variants (same geometry, no activation or focus).
- Feature-owned editable text uses the shared `InputState` inside a kit field frame; the owner keeps value, validation, and commit; view-level key handlers do not emulate text editing.
- Select popovers use a caller-owned GPUI `ListState` with virtual rows, height follows row count capped at 320 px. While open: arrows, Home/End, Page Up/Down, Enter/Space choose, Escape dismisses, and the highlighted row scrolls into view. Anchored rich popovers and menu cards call the owner's dismissal on Escape while they hold focus and stop propagation. The Settings select stays controlled by the Settings view.
- Stepped ranges use the shared `SliderScale` and `SliderState`; each value and thumb position comes from the same interval index, and endpoint values are selectable. Tick marks are opt-in for short, meaningful sets such as the four tab-icon counts. Owners apply every changed stop immediately and may coalesce file writes after the drag pauses. Pair dragging with a keyboard-operable numeric control when precision matters. Settings `NumberField` is a compact minus / editable value / plus control committing only validated, clamped values (native `InputState`); Settings and owner surfaces use `slider_control` / `slider_row`.
- **Positioning.** All anchored menus and popovers use the shared kit positioner: it measures the panel, flips each axis toward the side with more room, clamps inside an 8 px viewport inset, and limits the panel to the usable viewport. Owners supply anchor bounds (same window coordinate space) and content; never a fixed opposite-side location or private placement math.

### Tabs

Workspace and docked tab rows use `tab_item` (horizontal/vertical geometry; selected, dirty, busy, peek, focused, disabled states; shared close button; Enter/Space and orientation-aware arrow activation). `activity_marker` supplies the shared progress, warning, error, and success marks for agent tabs and previews. Workspace keeps ordering, drag/drop, persistence, rename, and close decisions. The kit's `Classic` style (the `TabStyle` default; the workspace renders [floating tabs](#floating-tabs) instead) is a flat 40 px row with content-sized widths, toolbar-surface bar and inactive tabs, an application-background active tab joining the workspace, hover-only horizontal close, and full-row selected fill with always-visible close for vertical tabs.

## Motion

`ui-kit/src/animation.rs` is the one motion engine. `Palette::motion` (`MotionPrefs`) carries the theme durations (`dur_fast` 120, `dur_base` 160, `dur_slow` 200 ms), the `ease_premium`/`ease_soft` curves, and a `MotionLevel`:

| Level | Behaviour |
|---|---|
| `Full` | fades, slides, size reveals |
| `Reduced` | fades only; offsets and reveals snap to the end state |
| `Off` | every animation collapses to a 10 microsecond floor |

GPUI divides by the duration every frame, so no duration is zero: all go through `MotionPrefs::resolve`. `animation::motion_level` maps `ThemeMetrics::animations` (`appearance.animations`) to the level. `system` is meant to follow the OS Reduce-motion preference but currently resolves to `Full` (`labonair-theme-ui` `resolve_animations`; no reachable platform API without new FFI).

GPUI 0.2.2 has no transforms or hover transitions, so the engine animates only opacity and layout; **hover stays instant on purpose**. `MotionExt` methods: `motion_fade_in`, `motion_slide_in_y` (a `top` lerp), `motion_reveal` (clipped width/height lerp), `motion_state_fade`, `motion_state`.

State transitions use `StateTransition` (previous state in element state): a layer mounting in its end state (startup, scrolling) does not animate, a flip fades, a flip mid-fade continues from the current amount. Build such layers unconditionally (never `when(on, ..)`), as the first child of a positioned parent. `motion_state(.., geometry = true, ..)` lerps a layout property (switch thumb `left`); `Reduced`/`Off` snap it, and `Off` requests no frames. Elements without a `Palette` use `state_fade_ambient`.

Applied by the kit: checkbox fill/tick, `switch` (track fade, thumb slide), segmented active pill, tab selected fill and ring, `ListItem`/`TreeRow` selection fill (hover stays under the fading fill), `disclosure` chevron crossfade (no rotation), and the text-field focus ring when the owner passes `TextFieldState::Focused`. Popovers, menus, and select lists rise 4 px (`POPUP_SLIDE`, `Full` only) while fading in; dialog scrims fade. The tree-row chevron and plain `modal_overlay` do not animate (use `modal_overlay_with_exit`).

### Exit state

Popovers, context menus, popover menus, select lists, and dialogs fade out before unmounting. The owner keeps a `Presence` (open/closing/closed) beside its open state: every dismissal path calls `request_close(now, &c.motion)`, render calls `tick(now, &c.motion)` once, the surface is built while `is_mounted()` using the `*_with_exit` variant with `closing = is_closing()`, and focus returns only when `tick` reports `PresenceStep::JustClosed`. The exit fade is `dur_fast`; repeated close requests do not restart it, reopening cancels it, `Off` closes at once, and a closing surface swallows pointer input. The plain functions (`popover`, `context_menu`, `popover_menu`, `select_popover`, `modal_overlay`) unmount instantly. For owners outside the kit, replace the `Option`/`bool` open flag with a `Presence` (`PresenceSlot` holds the data plus its `Presence`) and route Esc, outside click, and item click through `request_close`. Dock and sidebar reveal use `motion_reveal(id, c, Axis::Horizontal, from, to)` keyed by the open flag, applied only on a flip; tab-in fade uses `motion_fade_in` keyed by tab id.

## Pane chrome

`pane_bar` and `pane_frame` (`ui-kit/src/pane_bar.rs`) are generic (no tab or pane-kind knowledge). The bar is 32 px (`Density::pane_bar_height`) and reads left to right: the drag pill (`TabIcon`, optional status marker, title, path; on hover a rounded fill and the move glyph), the contributed detail (breadcrumb, repository, diff range), free space, the contributed items, then split right, split down, zoom and close. `HeaderContribution` (`pane_header.rs`) is the only way to add controls: `HeaderAction::icon` or `::label`, with selected, disabled and `opens_menu`, plus status entries; items scroll horizontally in a narrow pane. The free space moves the window where the caller says so (`window_drag`).

Contributed entries are always visible. Comfortable: no divider, no fill, semibold title (72 % opacity unfocused), actions only on the focused bar and on hover (they keep layout space). Compact: `line_subtle` hairline, pane surface fill, hover accent; no gap, rounding, or ring, and dividers are the tiling container's resize handles. The workspace shows a bar on every pane. Because GPUI clips to rectangles, the comfortable pane body is inset by `radius.lg * 0.3`; divider hit areas are 6 px wider than the gap. `PaneLayoutStyle` mirrors `appearance.paneLayout`.

## Settings widgets

`settings_group` is a `radius.lg` card on the `card` fill with `line_subtle` hairlines between rows and an optional caption. `settings_row` puts title and description left and a control right with an optional reset slot (minimum height 44 px, scaled by `control_space`); `SettingsRow::extra` adds notes under the description. Rows use 16 px top/bottom padding, the last row in a section 40 px below, and dividers only between rows of one section. `slider_row` pairs the shared slider with a fixed-width read-out; `slider_control` is the control half with a `disabled` switch for project scope. Inline owner views embedded in a card are row stacks with `line_subtle` hairlines and draw no card. `category_icon` is the 24 px app-icon tile before a category: original full-colour SVG artwork (squircle, gradient, gloss, edge, shadow) in `crates/shell/assets/categories/`, rendered by `svg_artwork(path)` at the element's output resolution; one set serves light and dark, and `CategoryIcon::Other` covers unknown pages. The Settings sidebar uses `ListItem` rows with a category icon; sections anchors are indented muted rows. Settings composes `TreeRow`, `NumberField`, search-field chrome, `text_field_surface`, buttons, segmented controls, select, `field_input`, badges, and `keybinding_hint`.

`preview_tile_group` renders radio-style tiles with a mini-window mock from theme colors (`TileMock`): color scheme (auto: half light, half dark), interface style, pane style, tab bar location, notification delivery, and theme. Tiles are fluid, and an unavailable tile remains visible, inert, and explains why. The selected tile has a constant 2 px `primary` ring (no layout shift) and a bold label; it has no extra background fill when focused. An unselected keyboard-focused tile uses the focus color. Arrows move and select among enabled tiles (wrapping), Enter/Space activate, the owner keeps the value.

`position_picker` is one tile holding a grid of sub-buttons for spatial choices (toast position). Rows are declared cell by cell and a cell may be empty. The selected sub-button is filled `primary` with a check; labels are tooltips. The tile is one tab stop, arrows move the selection spatially (skipping empty cells, wrapping).

## State notices

`state_bar` and `state_screen` (`ui-kit/src/state_notice.rs`) show persistent, actionable state of one surface; they are not toasts. Both are always opaque (alpha forced to 1, also over a translucent window material) and take a severity icon, a title, optional secondary children and action buttons (`button`, primary last). **Bar:** a `card` strip with a `line_subtle` hairline, placed above the content so it pushes the content down; for offers and recoverable states (resume offer, host status popover). **Screen:** replaces the content of a `relative()` parent (opaque, blocks input). Top to bottom: an optional **thumb tile** (a 132 px dimmed, static, read-only preview of what the surface last showed, passed by the owner as an element), the status card (icon, title, detail, actions) and an optional **log accordion** (`.log(header, body)`; the owner holds the open state, collapsed by default). It is the one problem screen for SSH connect and failure, SSH lost, SFTP unavailable, a hosted terminal link that is not live, and the stopped server ([ADR 0004](adr/0004-notifications-and-problems.md)). Problems are registered as specs in `labonair-problems`; blocking ones render this screen, transient ones become one notification via `Notification::problem`. Views render the state their owner reports and derive none. The SSH connect screen shows its stages with `stepper` (`ui-kit/src/stepper.rs`): equal-width numbered markers (24 px) joined by lines that fill `success` as steps complete; the failed stage is marked `error`.

## Floating tabs

`TabStyle::Floating` renders 28 px horizontal blocks with a 14 px radius and hover-only close.

- **Horizontal (titlebar):** the 32 px strip has a 16 px radius, 2 px padding and a 0.5 px rim. Round tabs are 28 px high with a 14 px radius; the optional Soft shape uses the configured smaller radius. Tabs have a 120 px flex basis, grow to at most 214 px, and shrink to 64 px; they use 6 px left padding, 9 px icon/text/action gaps and 10 px right padding. The title uses 13.5 px medium text on an 18 px line and fades over its final 30 px. The 18 px close target uses a 12 px glyph. Selected tabs use a single `float.tab_active` fill, faded with the state tween; unselected tabs hover to `float.hover`. Keyboard focus keeps a visible ring.
- **Vertical (Tabs panel):** `radius.md` blocks; selected = sunken fill, 1 px `line_subtle` ring, semibold label (the ring is nearly invisible against the sunken fill, so fill and weight carry selection); hover = accent. Column with 6 px padding, 2 px gaps.
- `tab_group_gap` uses a 1 × 16 px separator between pinned and unpinned tabs; `tab_drop_marker` is an absolutely positioned 2 px `primary` insertion bar (no layout shift).

The workspace renders every tab this way (`workspace/src/tab_strip.rs`), reading label, tooltip, icons, and status markers only from `tab_display`. The strip is shrinkable and scrolls horizontally; the selected tab scrolls into view once per selection change. Long titles fade and retain a full-title tooltip; dirty dot and status markers follow the title. The drop indicator is `tab_drop_marker` on the hovered block, on the side the reorder lands (`drop_side` mirrors `TabStore::reorder`), hidden for rejected drops (pinned onto unpinned, other Space). Strip menus drop from `Density::titlebar_height()`. New blocks fade in with `motion_fade_in` keyed by tab id.

A pane-group tab names itself from its panes: the user's rename wins, else "<active pane title> +N"; the panes' icons are stacked, a dirty editor marks the tab. Hovering such a tab (strip or sidebar, active or not) opens after 350 ms a `popover_with_exit` list of its panes (`ListItem`: icon, title, check on active; click focuses). It never opens over a context menu, another popover, a rename, or a drag, and replaces the tooltip.

**Tab icons**. Every source asset uses a 24 × 24 viewBox. Its front tile is 21 × 16 px with a 4.5 px radius; the 23 × 18 px rim extends by 1 px, and the 11 × 11 px mark is centered on the tile face. At 2× raster scale the face and rim are 42 × 32 px and 46 × 36 px, and the mark is 22 × 22 px. The rim is white at 95 % in light themes and 22 % in dark themes; a white gloss fades from 18 %. Codex and Bun have an extra fine outline. Stacks have a 20 px height and 23 / 28 / 33 px width for one / two / three icons. Older layers offset by 5 px horizontally and 0.8 px vertically, shrinking 1.6 px in height per depth; the front tile begins 1 px from the left and 2 px from the top of the stack area. Layers paint back-to-front, with the focused pane in front, and follow recent pane focus/open activity. Supported agents use official marks independently of status tracking; program and language tabs use matching brand marks where available, with their original palettes retained. Sources, license and attribution live in `scripts/tab-icon-sources/README.md`. Generated artwork comes from `scripts/gen-tab-icons.py`; `scripts/check.sh` verifies the generated SVGs match their sources. UI artwork uses `svg_artwork(path)`, whose cache key includes the target device-pixel size and whose raster is oversampled for smooth edges; `svg()` remains for monochrome vectors. Which icon applies is decided only by the Workspace's tab-icon registry. Strip, Tabs sidebar, Spaces popover, pane header, pane hover list and drag chips use it.

**Colour picker.** `ColorPicker` is the only colour control: a swatch trigger opening a popover with a shade grid and a hex field (Enter commits). `follow_theme_option` adds "Follow theme color", reported as `ColorChoice::Theme`.

**Drag and drop.** A dragged tab or pane shows `PaneDragChip` (tab icon and title on a `popover` surface, 12 px from the pointer). Over a pane area the drop zone is a `primary` highlight (18 % fill, 1 px 70 % ring) over the half the pane would occupy (whole pane for a swap), absolutely positioned and faded with `motion_fade_in`. A pane over a tab block highlights the block (it joins the group); over empty strip space it shows `tab_drop_marker` after the last tab of its Space (a new tab). Rejected targets (other Space, a tab onto itself, pinned merges, zoomed tab) show nothing. Esc cancels; strips scroll near their ends.

## Spaces popover

`render_spaces_popover` (`workspace/src/spaces_ui.rs`) is a 300 px `popover_with_exit`: a `list_header` "Spaces" row with a plus button above a `line_subtle` hairline; each Space is a 28 px `ListItem` (collapse chevron, name or inline rename field, muted tab count), the active Space selected with a semibold label. There is no color badge. Tab rows are indented `ListItem`s with the tab's icons. Recent Projects is a collapsible section with indented folder rows and a hover-only remove button; the pinned footer holds "New space" and "Open Local Folder". Each Space has one hover-only "..." button opening a `context_menu_with_focus` (New Tab, Rename, reorder, Remove Space; Remove Space asks through `confirm_dialog` and deletes the Space for every window). The popover is keyboard-complete: it takes focus when it opens, Up/Down/Tab move between the focusable `ListItem` rows, Enter or Space activates, Right opens the actions menu of a Space, Escape closes the menu first and then the popover. While that menu is up an outside click does not dismiss the popover, so Rename can reach the inline field; dismissing the popover during a rename commits the name, Esc in the field cancels only the rename. The sidebar uses the same header rows.

Workspace-owned surfaces (Spaces popover, per-Space menu, tab context menu, new-tab menu, sidebar new-space dropdown) each live in a `PresenceSlot`: every dismissal calls `close`, `tick` runs once at the top of `Workspace::render`, and focus returns to the active pane only when a surface just unmounted and no rename or other menu is up. The explorer delete confirmation and SFTP permissions/properties dialogs use the same recipe with `modal_overlay_with_exit`; the snippets modal keeps `modal_overlay` (its open state spans several fields). Docks reveal on a flip of their open flag (`workspace/src/dock_reveal.rs`): open grows with `motion_reveal`, close stays mounted for `dur_slow` while shrinking and fading; startup, a zoomed dock, and `Off` snap.

## Interaction states, layout, review

- Every interactive component defines normal, hover, pressed, selected, focused, disabled, and error states where applicable; keyboard focus stays visibly distinguishable. GPUI 0.2.2 exposes neither native accessibility roles (ARIA-style name/value/expanded) nor keyboard-versus-pointer focus modality, so shared controls keep one visible focus treatment for both and rely on visible focus, tooltips, and keyboard behavior. This is a documented limitation, not screen-reader parity; reassess when GPUI exposes a semantics API.
- **Accessibility status.** Open gap: no accessible roles/names for custom controls. Follow-up condition: a GPUI upgrade that ships a semantics/accessibility API; until then no per-control workarounds.
- Use a consistent spacing scale; keep permanent chrome minimal; use progressive disclosure for secondary actions. Lists define selection, focus, empty, loading, and error behavior; long lists use a bounded, scrollable, or virtualized container.
- User-facing error explanations belong in the notification dropdown. A local error state may block an invalid action or mark an invalid control but must not add a second inline message for the same failure.
- **Surface ownership:** feature views own composition and domain content; the kit owns interaction mechanics and visual variants; the shell owns only placement of permanent zones and overlay anchors.
- **Review rule:** a UI change is incomplete until checked at normal, narrow, focused, empty, loading, and error states. Screenshots or a visual comparison are required for shell and shared-component changes (see [`testing.md`](testing.md)).
