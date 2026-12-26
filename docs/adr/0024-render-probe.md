# ADR 0024: Render probe overlay

## Status

Accepted

## Context

Render cost is only visible through opt-in `labonair::perf` trace spans, which need a log capture and a graphical host to read. Optimizing the render path (cached views, terminal grid painting) needs a live, per-area answer to "which part of the window rebuilds how often". The probe must not become a second chrome surface, a setting, or a measurement source parallel to the trace spans.

## Decision

1. **One foundation module.** `labonair_ui_kit::render_probe` owns the `RenderProbe` global (enabled flag, per-zone counters) and the overlay view. No product crate holds probe state.
2. **A zone is a render owner, not a layout region.** Each `Render` impl that wants a number calls `render_probe::enter(zone, cx)` once per render and adds the result with `.children(..)` as the last child of its root. `zone` is a `&'static str` naming the view (`titlebar`, `workspace`, `status_bar`, `toasts`, `key_hints`, `modal_layer`, `tabs_panel`, the four panels, `terminal`, `editor`, `sftp`). Regions that are only render methods of one entity (docks, split tree, tab strip inside `workspace`) share that entity's zone; they get their own zone only by becoming an entity.
3. **Cost when off.** `enter` does one global lookup and returns `None`. Nothing is recorded while the probe is off.
4. **Measured value.** Renders in the last second per zone, plus the total since the probe was enabled. The label view is a separate entity per zone, refreshed by one ticker task that exists only while the probe is on; a label refresh dirties its zone (GPUI dirties all ancestors of a notifying view), so the zone's next `enter` after a refresh is not counted, and a label is refreshed only when its numbers changed. The probe therefore does not inflate what it measures.
5. **Overlay.** A non-interactive, semi-transparent tint (colour derived from the zone name) with a centered label `zone · N/s · total`. While the pointer is over the zone the tint and label are hidden (`hover` opacity 0). Hit-testing is unaffected.
6. **Command, no persistence.** `view::ToggleRenderOverlay` is a Workspace-owned toggle command (ADR 0005) over the `RenderProbe` flag, with no default binding. The state is process memory only and is off at every start. There is no setting and no keymap entry.
7. **Trace spans stay.** `labonair::perf` spans measure render duration; the probe measures render frequency. Neither replaces the other.

## Consequences

- Panels and views depend on `labonair-ui-kit` (they already do); no new crate edge.
- A zone with no `enter` call is invisible to the probe. Adding a view means adding one line.
- Splitting a region into its own entity automatically makes its render rate visible, which is the intended path before any `.cached()` work.
- `debug::*` stays debug-only (ADR 0005); the probe is a `view::` command so release builds can measure.
