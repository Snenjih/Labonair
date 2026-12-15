// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shared stepped slider interaction and rendering.

use gpui::{
    canvas, div, prelude::FluentBuilder, px, relative, AnyElement, App, AppContext, Bounds,
    Context, DragMoveEvent, Empty, Entity, EntityId, EventEmitter, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, RenderOnce,
    StatefulInteractiveElement, StyleRefinement, Styled, Window,
};
use gpui_component::StyledExt;

use crate::{palette::Palette, DISABLED_OPACITY};

/// A bounded slider range split into equally spaced intervals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderScale {
    min: f64,
    max: f64,
    intervals: usize,
    ticks: bool,
}

impl SliderScale {
    /// Create a scale with `intervals + 1` selectable values, including both endpoints.
    pub const fn new(min: f64, max: f64, intervals: usize) -> Self {
        assert!(min < max);
        assert!(intervals > 0);
        Self {
            min,
            max,
            intervals,
            ticks: false,
        }
    }

    /// Show a tick mark for every selectable value.
    pub const fn with_ticks(mut self) -> Self {
        self.ticks = true;
        self
    }

    /// The distance between adjacent selectable values.
    pub fn step(self) -> f64 {
        (self.max - self.min) / self.intervals as f64
    }

    /// The minimum selectable value.
    pub fn min(self) -> f64 {
        self.min
    }

    /// The maximum selectable value.
    pub fn max(self) -> f64 {
        self.max
    }

    /// The number of intervals between the endpoints.
    pub fn intervals(self) -> usize {
        self.intervals
    }

    fn value_at(self, index: usize) -> f64 {
        if index == 0 {
            self.min
        } else if index == self.intervals {
            self.max
        } else {
            self.min + self.step() * index as f64
        }
    }

    fn index_for(self, value: f64) -> usize {
        let fraction = ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0);
        (fraction * self.intervals as f64).round() as usize
    }

    fn fraction_at(self, index: usize) -> f32 {
        index as f32 / self.intervals as f32
    }

    fn index_at_fraction(self, fraction: f32) -> usize {
        (f64::from(fraction.clamp(0.0, 1.0)) * self.intervals as f64).round() as usize
    }
}

/// The selected value of a slider, emitted whenever the pointer crosses a stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliderEvent {
    Change(f64),
}

/// Caller-owned slider value and interaction state.
pub struct SliderState {
    scale: SliderScale,
    index: usize,
    bounds: Bounds<Pixels>,
}

impl SliderState {
    /// Create the state at the nearest selectable value to `initial`.
    pub fn new(scale: SliderScale, initial: f64) -> Self {
        Self {
            scale,
            index: scale.index_for(initial),
            bounds: Bounds::default(),
        }
    }

    /// The currently selected value.
    pub fn value(&self) -> f64 {
        self.scale.value_at(self.index)
    }

    /// Move to the nearest selectable value without emitting a user-change event.
    pub fn set_value(&mut self, value: f64, cx: &mut Context<Self>) {
        let index = self.scale.index_for(value);
        if self.index != index {
            self.index = index;
            cx.notify();
        }
    }

    fn fraction(&self) -> f32 {
        self.scale.fraction_at(self.index)
    }

    fn set_from_position(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.bounds.size.width <= px(0.0) {
            return;
        }
        let fraction = ((position.x - self.bounds.left()) / self.bounds.size.width).clamp(0.0, 1.0);
        let index = self.scale.index_at_fraction(fraction);
        if index != self.index {
            self.index = index;
            cx.emit(SliderEvent::Change(self.value()));
            cx.notify();
        }
    }
}

impl EventEmitter<SliderEvent> for SliderState {}

impl Render for SliderState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Clone)]
struct SliderDrag(EntityId);

impl Render for SliderDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A horizontal slider styled from the shared palette.
#[derive(IntoElement)]
pub struct Slider {
    state: Entity<SliderState>,
    c: Palette,
    disabled: bool,
    style: StyleRefinement,
}

/// Build a horizontal slider over caller-owned state.
pub fn slider(state: &Entity<SliderState>, c: Palette) -> Slider {
    Slider {
        state: state.clone(),
        c,
        disabled: false,
        style: StyleRefinement::default(),
    }
}

impl Slider {
    /// Keep the slider visible but inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for Slider {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.clone();
        let entity_id = state.entity_id();
        let snapshot = state.read(cx);
        let fraction = snapshot.fraction();
        let intervals = snapshot.scale.intervals;
        let ticks = snapshot.scale.ticks;
        let c = self.c;
        let disabled = self.disabled;

        let fill = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(relative(fraction))
            .rounded_full()
            .bg(c.primary);
        let tick_marks = if ticks {
            (0..=intervals)
                .map(|index| {
                    div()
                        .absolute()
                        .top(px(-3.0))
                        .left(relative(index as f32 / intervals as f32))
                        .ml(-px(0.5))
                        .w(px(1.0))
                        .h(px(9.0))
                        .rounded_full()
                        .bg(c.muted)
                        .into_any_element()
                })
                .collect::<Vec<AnyElement>>()
        } else {
            Vec::new()
        };
        let thumb = div()
            .absolute()
            .top(px(-6.5))
            .left(relative(fraction))
            .ml(-px(8.0))
            .size_4()
            .rounded_full()
            .bg(c.primary.opacity(0.5))
            .flex()
            .items_center()
            .justify_center()
            .child(div().size_3().rounded_full().bg(c.primary));
        let measured_state = state.clone();
        let measure = canvas(
            move |bounds, _, cx| {
                measured_state.update(cx, |state, _| state.bounds = bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let root = div()
            .id(("slider", entity_id))
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(c.space(28.0))
            .refine_style(&self.style)
            .when(disabled, |root| root.opacity(DISABLED_OPACITY))
            .child(
                div()
                    .id("slider-track")
                    .relative()
                    .w_full()
                    .h(px(2.0))
                    .rounded_full()
                    .bg(c.primary.opacity(0.22))
                    .child(fill)
                    .children(tick_marks)
                    .child(thumb)
                    .child(measure),
            );

        if disabled {
            root
        } else {
            root.on_mouse_down(
                MouseButton::Left,
                window.listener_for(&state, |state, event: &MouseDownEvent, _, cx| {
                    state.set_from_position(event.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_drag(SliderDrag(entity_id), |drag, _, _, cx| {
                cx.new(|_| drag.clone())
            })
            .on_drag_move(window.listener_for(
                &state,
                move |state, event: &DragMoveEvent<SliderDrag>, _, cx| {
                    if event.drag(cx).0 == entity_id {
                        state.set_from_position(event.event.position, cx);
                    }
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SliderScale;

    #[test]
    fn scale_distributes_stops_evenly_and_keeps_endpoints() {
        let scale = SliderScale::new(0.0, 3.0, 3);
        assert_eq!(scale.value_at(0), 0.0);
        assert_eq!(scale.value_at(1), 1.0);
        assert_eq!(scale.value_at(2), 2.0);
        assert_eq!(scale.value_at(3), 3.0);
        assert_eq!(scale.fraction_at(0), 0.0);
        assert_eq!(scale.fraction_at(1), 1.0 / 3.0);
        assert_eq!(scale.fraction_at(2), 2.0 / 3.0);
        assert_eq!(scale.fraction_at(3), 1.0);
        for index in 0..=scale.intervals() {
            assert_eq!(scale.index_at_fraction(scale.fraction_at(index)), index);
        }
        assert_eq!(scale.index_for(-2.0), 0);
        assert_eq!(scale.index_for(8.0), 3);
    }

    #[test]
    fn fractional_scale_uses_equal_intervals() {
        let scale = SliderScale::new(0.5, 2.0, 30);
        assert_eq!(scale.value_at(0), 0.5);
        assert!((scale.value_at(1) - 0.55).abs() < f64::EPSILON * 4.0);
        assert_eq!(scale.value_at(30), 2.0);
        assert_eq!(scale.index_for(1.51), 20);
    }
}
