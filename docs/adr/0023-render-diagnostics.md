# ADR 0023: Render diagnostics are an opt-in overlay owned by one crate

## Status

Accepted

## Context

GPUI draws one scene per window and re-renders every view without a cached style on each draw, so there is no frame rate per area and a plain render count equals the frame count. Measuring where time goes needs, per view, how often it renders, how often it was invalidated, and how long `render` takes. The Metal HUD (`MTL_HUD_ENABLED=1`) already shows FPS, GPU time and memory.

## Decision

1. `labonair-render-diagnostics` is the one owner of the render recorder (`RenderRecorder`), the `RenderDiagnostics` state global, the table overlay (`RenderDiagnosticsOverlay`) and the repaint flash. Views only call `render_probe` and append `RenderProbe::flash_layer`; they hold no diagnostics state and no recorder.
2. The settings `workspace.renderDiagnosticsOverlay` and `workspace.renderDiagnosticsFlash` hold the two switches and default to `false` ([ADR 0003](0003-settings-owner-surfaces.md)). The toggle commands `view::ToggleRenderDiagnosticsOverlay` and `view::ToggleRenderDiagnosticsFlash` are settings-owned boolean toggles ([ADR 0005](0005-commands.md)); no diagnostics command writes anywhere else.
3. The shell composes the overlay entity at the window root next to the notification-owned toast overlay ([ADR 0004](0004-notifications-and-problems.md)). It is not permanent chrome: with the overlay setting off it renders an empty element, it has no statusbar item, and it takes no pointer input.
4. With both switches off a probe is an empty value: one global lookup, no clock read, no allocation, no lock. Timing and recording start only while a switch is on.
5. Every view reports two counts: renders, and renders of a view that was invalidated (`notify` on it or on a descendant), told apart by `Window::is_view_dirty`, the one addition to the vendored GPUI. The flash marks only invalidated views; ancestors of an invalidated view are invalidated too, so the chain to the root flashes.
6. While a switch is on, a timer in the overlay redraws the window with `Window::refresh`, which invalidates no view, so the timer neither counts as an invalidation nor restarts a flash. It still adds renders to the render count.
7. A probe times the body of the view's `render` function. Layout, paint and GPU time are outside it and belong to the Metal HUD and `labonair::perf` spans.
8. The flash layer and the table use `labonair-ui-kit` surfaces and `Palette` tokens only.

## Consequences

- Feature crates that render a probed view depend on `labonair-render-diagnostics`; the crate depends only on settings, theme and ui-kit.
- The shell and titlebar are probed for the table but never flash: the shell is the whole window and the titlebar returns different root elements per layout.
- A new probed view adds one `render_probe` line and one `flash_layer` child.
- `scripts/lint-repo.py` rule R27 keeps clock reads and recorder state inside the owner crate.
