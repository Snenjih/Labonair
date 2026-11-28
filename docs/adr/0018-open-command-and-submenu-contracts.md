# 0018: Open command and submenu contracts

## Status

Accepted

## Context

An audit of the command palette found one structural problem behind most of its smells: the contract between the palette and the capabilities that feed it was *closed*.

- `CommandId` was a ~240-variant enum in `labonair-command-palette-core`, mirrored by a hand-maintained `ACTION_NAMES` table with linear lookups and a `panic!` for a missing entry. Every new command in any crate edited the core crate.
- `CommandSubmenu` (core), `Page` (palette) and `RowKey` (palette) were three enums describing the same pages, and `SubmenuAction` carried every feature's action (`SetColorMode`, `OpenForwardEditor`, `KillBackgroundTerminal`, …). A new picker meant four coordinated edits across two crates (`SubmenuAction`, `RowKey`, `row_key_for_action`, `dispatch`), and the translation `SubmenuAction → RowKey → SubmenuAction` was ~100 lines of boilerplate. Theme and editor-theme picks even round-tripped `String → enum → String` inside the view.
- The view carried feature knowledge: page titles, icons, placeholders and empty hints per page (four parallel `match`es), a theme live-preview special case, a `SwitchTab`-only subtitle, a second copy of the boolean-toggle state table (`palette_toggle_state`), and a `Language Server` section rename by string comparison.
- Recents were persisted by a synchronous `std::fs` call on the GPUI thread, silently ignoring errors, and could only round-trip built-in ids. Rows were rebuilt (and every candidate re-lowercased and re-allocated) up to three times per key press. The list never scrolled the selection into view.
- Action dispatch tried every registered owner in turn instead of routing to one.

## Decision

1. **`CommandId` is an open value.** It wraps the persisted action name (`CommandId(&'static str)`); the name *is* the identity, so there is no second table. Owner crates define ids next to their provider with `CommandId::new("ns::Action")`; uniqueness is enforced by `CommandRegistry` (O(1) index). The associated constants for the former variants stay as a compatibility block in `command_id.rs`; each is removed once its owner crate defines it. Legacy action names resolve through one `LEGACY_ALIASES` table.
2. **Submenus are open and self-describing.** `CommandSubmenu` is likewise a string-backed id. `SubmenuDescriptor` carries everything needed to *present* a page — title, icon, placeholder, empty hint, count noun, and an optional preview-reset action — and `SubmenuItem` may override section and icon and carry a per-row live-preview action. The palette has no per-page tables and no `Page` enum; "root" is simply "no submenu". Descriptor-only snapshots describe pages whose rows come from the dynamic-row hook.
3. **Row actions are owner-routed and opaque.** `SubmenuAction` is reduced to `RunCommand`, the palette-internal `Drill`, and `Owner(PaletteAction)`. `PaletteAction { owner, kind, args }` is routed by `PaletteActionHandlerRegistry` to *the one* owner registered under `owner` (hash lookup, no try-everyone chain). The vocabulary belongs to the producing crate, which exposes typed constructors/decoders (`TerminalPaletteAction`, `EditorPaletteAction`, `connect_host_action`, `forwards::decode_action`, …); the workspace executes terminal/editor/workspace actions because it owns tabs and editors, but does not define their vocabulary. This is not a global stringly-typed event bus: the string payload is private to producer and handler crate.
4. **Previews are generic.** The theme-specific preview code in the view is replaced by `SubmenuItem::preview` / `SubmenuDescriptor::preview_reset`; the palette emits on change only and reverts once.
5. **The palette is presentation.** It is split into `model` (data), `rows` (pure, unit-tested row building: filter, rank, group), `fuzzy` (a reusable `Matcher` that allocates nothing per candidate), `recent`, `settings_read` and `view`. Rows are cached per input change (`RowsKey`). Toggle state comes only from the settings toggle table; `toggle_pref_key` is removed. Recents persist action names (so owner ids round-trip), load off-thread, resolve against the live command list, and are written once on close off-thread, with failures logged.
6. **Shared surfaces.** The overlay uses the ui-kit `modal_overlay`, `ListItem`, `list_header`, `list_separator`, `empty_state`, and `Palette::space`/`text` tokens; the keyboard selection now scrolls into view.

## Consequences

- Adding a command or picker touches only the owning crate (descriptor, snapshot, and a handler under its own owner name). The core and palette crates do not change.
- Page text and icons that moved into owner descriptors were normalised where they had drifted (for example `App Theme` / `App Themes` are now one title).
- `Page`, `RowKey`'s per-feature variants, `ACTION_NAMES`, `toggle_pref_key`, `PaletteAction::{Submenu,PreviewAppTheme,PreviewIconTheme}` and the per-feature `SubmenuAction` variants are removed with no shim.
- The `CommandId` constants and `CommandSubmenu` constants in core are a documented, shrinking compatibility block rather than the extension mechanism.
- Not done here: the shell still snapshots all submenus when the palette opens (lazy per-page snapshots would need a GPUI-aware registry); `KeybindDisplay` stays in the palette crate (ADR-free, tracked in `gotchas.md`).
