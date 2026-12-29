# ADR 0025: Cached views and window refresh on global change

## Status

Accepted

## Context

GPUI calls `render` of every view that is not cached on every frame, whatever notified. Measured with the render probe (ADR 0024): every zone rendered at the window's frame rate (80–144 per second while a terminal printed output), and every notify, including the probe's own label refresh, re-rendered titlebar, status bar and all docks. A cached view is skipped until it or an entity it read during its last render notifies; it does not observe globals.

## Decision

1. **Mount sites cache.** A view whose layout is fixed by its mount site is mounted as `AnyView::from(entity).cached(style)`, where `style` is exactly the size the site gives it. Today: the titlebar strip (top and bottom layout), the status bar, and every dock panel.
2. **Views that cannot state a size are not cached.** Status items (content-sized), the sidebar-mode titlebar (a button), toasts, key hints and the modal layer stay uncached.
3. **Entity reads are the dependency list.** A cached view must read all render-relevant state through entities (`Entity::read`/`update`), or observe the source and `cx.notify()`.
4. **Globals refresh all windows.** `SettingsStore`, `Commands` and `GlobalActiveTheme` are globals a cached view cannot track. The shell calls `cx.refresh_windows()` when any of them changes, which ignores caching for that frame.
5. **The workspace and its ancestors are not cached.** GPUI marks every ancestor of a notifying view dirty, so they re-render whenever a descendant does.

## Consequences

- A new view that reads a different global in `render` must observe it and notify, or be added to decision 4.
- A cached mount whose size can vary is a bug; the style and the view's root must agree.
- Render counts per zone now differ; the probe shows which views the cache skips.
