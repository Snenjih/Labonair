# ADR 0050: No Titlebar With Sidebar Tabs; Remove the Header Zen Setting

## Status

Accepted

## Context

With `appearance.tabsLocation = "sidebar"` the titlebar only held the global
menu button, so an almost empty 40 px bar stayed at the top. Separately,
`appearance.zenModeShowHeader` could hide the titlebar and with it window
dragging and the global menu.

## Decision

- With the tabs in the sidebar the titlebar is not composed at all. With
  `"titlebar"` nothing changes.
- The global menu button moves to the Tabs sidebar footer, next to New Space.
  The titlebar's New Tab and back/forward buttons join it, under their existing
  settings.
- The OS window controls own one top corner: top left on macOS, top right on
  Windows and Linux. The side dock on that edge insets itself when open;
  otherwise the pane area does (the corner pane bar, or a strip above content
  that has no bar). The choice is the pure function
  `labonair_workspace::window_corner::window_corner`.
- The inset is the window drag region (double click zooms). While the Tabs panel
  is off screen it also carries "Show Tabs Sidebar" and the global menu, so
  neither depends on the statusbar, which Zen mode hides.
- The shell lends the workspace the menu view and the platform drag handlers
  (`WindowChrome`); the workspace gains no shell dependency.
- `appearance.zenModeShowHeader` and `view::ToggleZenModeHeader` are removed.
  Zen mode toggles only the statusbar. The old settings key is ignored as an
  unknown key; keymaps naming the removed command stay valid and the binding
  does nothing.

## Consequences

- In sidebar mode the corner surface loses some space to the inset, and a lone
  pane gets a 40 px strip only when the pane area owns the corner.
- Without a titlebar the drag area is limited to the corner inset.
- The app still draws no caption buttons; the Windows/Linux inset reserves their
  corner and has only been unit tested.
