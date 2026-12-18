# ADR 0002: Universal panes and shell chrome

## Status

Accepted

## Context

Every tab kind needs the same tiling, focus, zoom, drag and drop and pane chrome. Separate split engines per kind (terminal tree, editor-internal split tree) cannot offer that.

## Decision

1. A Workspace tab owns a pane tree (a pane group). Every pane, a lone one included, renders inside a frame with a pane bar. Zoom, dimming and the active-pane outline apply from two panes on.
2. `labonair-workspace` is the only owner of tab layout: tiling, focus, zoom and drag and drop. Its pane registry holds, per `PaneKind`, the title and path description, the surface fill and the built-in header contributors. Workspace owns header composition; it exposes no cross-crate registration hook. The adapter of a kind also supplies the body, focus, `can_split` and `split_clone`. Capability crates keep owning their view state and behavior. The pane tree itself lives in `labonair-layout` and is shared with the server ([ADR 0007](0007-server-authoritative-workspace.md)).
3. There are no editor-internal splits. Splitting an editor pane creates a new Editor pane with its own view state on the same editor-owned document (shared buffer, independent selections, scroll and folds).
4. The pane bar is the only header of a pane, generic shared chrome in `labonair-ui-kit`. Workspace composes each built-in `HeaderContribution` (context detail, `HeaderAction`s, status) and never draws a second pane toolbar above its content; the SFTP browser keeps one list header per side, which belongs to the file list. The icon-and-title pill is the pane's drag handle. The surface fill covers bar, padding and content, so no theme can end up with a differently coloured ring around a terminal.
5. Layout style is `appearance.paneLayout`: `comfortable` (floating, rounded panes with a gap) or `compact` (edge to edge, square, hairline dividers).
6. Zoom is a per-tab overlay of one pane; sibling panes stay laid out so terminal sizes do not change. Zoom is not persisted.
7. Singleton kinds (Git Graph, Diff, Onboarding; `PaneKind::is_singleton`) cannot be split but can be moved between panes and tabs; opening one again focuses the existing pane. Keymap management is a full-page surface in Settings, not a workspace pane or tab ([ADR 0003](0003-settings-owner-surfaces.md)).
8. Split and focus commands are `pane::*` contributions with stable ids in the canonical command and keymap registries, valid in every pane kind.
9. Tabs and panes are interchangeable by drag and drop: a pane can be dropped on a pane zone (move or swap), a tab block (join that group) or empty strip space (new tab); a whole tab merges into a pane zone as a nested group. Smart tiling (longer axis, `DEFAULT_MIN_WIDTH` 240 x `DEFAULT_MIN_HEIGHT` 120 px) decides the split; a drop without room is rejected and reported. Drops stay inside one Space, never merge a pinned tab away, and are disabled while the target tab is zoomed. Mechanics are in [`architecture.md`](../architecture.md) ("Drag and drop", "Hover list").

10. With the tabs in the sidebar, or `appearance.tabBarPosition == "bottom"`, the titlebar is not composed. With `appearance.tabsLocation == "titlebar"` and `tabBarPosition == "top"`, the titlebar stays as before.
11. `appearance.tabBarPosition` (`"top"` | `"bottom"`) applies only when `tabsLocation == "titlebar"`. The bottom tab strip and global menu sit directly above the statusbar; the tab strip remains visible when Zen mode hides the statusbar.
12. The global menu button lives in the Tabs sidebar footer next to New Space in sidebar mode. In bottom mode it joins the tab strip. The titlebar's New Tab and back/forward buttons join the tab strip under their existing settings.
13. The OS window controls own one top corner: top left on macOS, top right on Windows and Linux. The side dock on that edge insets itself when open; otherwise the pane area does (the corner pane bar, or a strip above the empty surface). The pure function `labonair_workspace::window_corner::window_corner` chooses.
14. Without a titlebar the inset is the window drag region (double click zooms). In sidebar mode, while the Tabs panel is off screen it also carries "Show Tabs Sidebar" and the global menu, so neither depends on the statusbar, which Zen mode hides.
15. The shell lends the workspace the menu view and platform drag handlers (`WindowChrome`); the workspace has no shell dependency.
16. Zen mode toggles only the statusbar.
17. Without a titlebar, the upper pane bars and side-dock strips move the window (double click zooms); the corner pane bar also carries the window-controls inset. `appearance.sidebarStyle` (`"floating"` | `"integrated"`, only with `tabsLocation = "sidebar"`) chooses whether the Tabs dock is a floating card or sits on the window background without card, rim or shadow.
18. The titlebar tab strip is transparent and unframed. A selected tab uses only `float.tab_active`, with no shadow. There is no separate titlebar-tab backdrop setting or track theme token.

## Consequences

- One split engine serves every pane kind.
- Per-tab view maps in `Workspace` are keyed by pane id.
- Layout recovery drops unknown leaves and never discards user file contents.
- Without a titlebar the corner surface loses some space to the inset.
- Without a titlebar the drag areas are the corner inset, the free space of the top pane bars and the dock strips; in sidebar mode, the corner also provides rescue buttons while the Tabs panel is hidden.
- The app draws no caption buttons; the Windows/Linux inset reserves their corner and is only unit tested.
