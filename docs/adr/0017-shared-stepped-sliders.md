# ADR 0017: Shared stepped sliders

## Status

Accepted

## Context

The application uses sliders for values with fixed steps. The current component rounds emitted values but positions its thumb at the raw pointer position, and feature views defer applying changes while dragging. The control and the selected value can therefore disagree during interaction.

## Decision

1. `labonair-ui-kit` owns slider interaction and geometry. Feature owners keep slider values, units, runtime effects, and persistence.
2. A slider scale is a bounded range split into an integer number of equal intervals. Its selectable values and thumb positions use the same interval index. Tick marks are opt-in.
3. Owners apply each changed slider value immediately. They may coalesce persistence after interaction pauses.

## Consequences

- Application sliders use the ui-kit control instead of the `gpui-component` slider.
- Slider ranges must have at least one interval, and exact endpoints are selectable.
