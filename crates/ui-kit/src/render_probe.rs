// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Render probe: a per-view overlay showing how often each view re-renders
//! (ADR 0024).
//!
//! A view calls [`enter`] once per `render` and adds the result as the last
//! child of its relatively positioned root. While the probe is off `enter`
//! is one global lookup and records nothing.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, px, App, AppContext, Context, Entity, Global, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Task, Window,
};
use gpui::{AnyElement, ElementId};

use crate::{code_font, ui_text, Palette};
use labonair_theme_tokens::GlobalActiveTheme;

const RATE_WINDOW: Duration = Duration::from_secs(1);
const LABEL_REFRESH: Duration = Duration::from_millis(250);
const TINT_ALPHA: f32 = 0.22;

/// Render timestamps of one zone inside the rate window, plus its lifetime total.
#[derive(Default)]
struct ZoneStats {
    recent: VecDeque<Instant>,
    total: u64,
    /// The numbers the label currently shows.
    shown: (usize, u64),
    /// The label refresh dirties its zone (GPUI dirties every ancestor of a
    /// notifying view); the next `enter` of that zone is that echo, not a render
    /// of its own.
    echo_pending: bool,
}

impl ZoneStats {
    fn record(&mut self, now: Instant) {
        self.total += 1;
        self.recent.push_back(now);
        self.prune(now);
    }

    fn prune(&mut self, now: Instant) {
        while self
            .recent
            .front()
            .is_some_and(|at| now.duration_since(*at) > RATE_WINDOW)
        {
            self.recent.pop_front();
        }
    }

    fn per_second(&mut self, now: Instant) -> usize {
        self.prune(now);
        self.recent.len()
    }

    /// Records a render unless it is the echo of a label refresh.
    fn enter(&mut self, now: Instant) {
        if std::mem::take(&mut self.echo_pending) {
            return;
        }
        self.record(now);
    }

    /// The numbers to show if they differ from the shown ones; marks the echo.
    fn refresh(&mut self, now: Instant) -> bool {
        let current = (self.per_second(now), self.total);
        if current == self.shown {
            return false;
        }
        self.shown = current;
        self.echo_pending = true;
        true
    }
}

/// Probe state: the enabled flag, the counters, the label views and the
/// ticker that refreshes them. Absent from the app until first enabled.
#[derive(Default)]
pub struct RenderProbe {
    enabled: bool,
    zones: HashMap<&'static str, ZoneStats>,
    labels: HashMap<&'static str, Entity<ZoneLabel>>,
    _ticker: Option<Task<()>>,
}

impl Global for RenderProbe {}

/// Whether the overlay is currently on.
pub fn is_enabled(cx: &App) -> bool {
    cx.try_global::<RenderProbe>()
        .is_some_and(|probe| probe.enabled)
}

/// Turns the overlay on or off. Turning it off drops all counters and labels.
pub fn set_enabled(enabled: bool, cx: &mut App) {
    if is_enabled(cx) == enabled {
        return;
    }
    if !enabled {
        cx.set_global(RenderProbe::default());
        return;
    }
    let ticker = cx.spawn(async move |cx| loop {
        cx.background_executor().timer(LABEL_REFRESH).await;
        let alive = cx.update(|cx| {
            let now = Instant::now();
            if !cx.has_global::<RenderProbe>() {
                return;
            }
            let RenderProbe { zones, labels, .. } = cx.global_mut::<RenderProbe>();
            let changed: Vec<_> = zones
                .iter_mut()
                .filter_map(|(zone, stats)| stats.refresh(now).then_some(*zone))
                .filter_map(|zone| labels.get(zone).cloned())
                .collect();
            for label in changed {
                label.update(cx, |_, cx| cx.notify());
            }
        });
        if alive.is_err() {
            break;
        }
    });
    cx.set_global(RenderProbe {
        enabled: true,
        _ticker: Some(ticker),
        ..RenderProbe::default()
    });
}

/// Records one render of `zone` and returns its overlay while the probe is on.
pub fn enter(zone: &'static str, cx: &mut App) -> Option<AnyElement> {
    let probe = cx
        .try_global::<RenderProbe>()
        .filter(|probe| probe.enabled)?;
    let existing = probe.labels.get(zone).cloned();
    let label = match existing {
        Some(label) => label,
        None => {
            let label = cx.new(|_| ZoneLabel { zone });
            cx.global_mut::<RenderProbe>()
                .labels
                .insert(zone, label.clone());
            label
        }
    };
    cx.global_mut::<RenderProbe>()
        .zones
        .entry(zone)
        .or_default()
        .enter(Instant::now());
    Some(label.into_any_element())
}

/// The overlay of one zone. A separate entity, so refreshing the text never
/// re-renders the zone it describes.
struct ZoneLabel {
    zone: &'static str,
}

impl Render for ZoneLabel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (per_second, total) = cx
            .try_global::<RenderProbe>()
            .and_then(|probe| probe.zones.get(self.zone))
            .map(|stats| stats.shown)
            .unwrap_or_default();
        let text_color = cx
            .try_global::<GlobalActiveTheme>()
            .map(|active| Palette::from_theme(&active.0).fg);
        div()
            .id(ElementId::Name(self.zone.into()))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(self.zone))
            .when_some(text_color, |label, color| label.text_color(color))
            .font(code_font(cx))
            .text_size(ui_text(cx, 11.0))
            .hover(|style| style.opacity(0.0))
            .child(
                div()
                    .max_w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_hidden()
                    .px(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.zone),
                    )
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("{per_second}/s · {total}")),
                    ),
            )
    }
}

/// A stable translucent colour per zone name, so neighbouring zones differ.
fn tint(zone: &str) -> Hsla {
    let hash = zone.bytes().fold(0xcbf2_9ce4_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    hsla((hash % 360) as f32 / 360.0, 0.7, 0.5, TINT_ALPHA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_counts_only_renders_inside_the_window() {
        let start = Instant::now();
        let mut stats = ZoneStats::default();
        stats.record(start);
        stats.record(start + Duration::from_millis(400));
        stats.record(start + Duration::from_millis(900));
        assert_eq!(stats.per_second(start + Duration::from_millis(950)), 3);
        assert_eq!(stats.per_second(start + Duration::from_millis(1500)), 1);
        assert_eq!(stats.per_second(start + Duration::from_secs(5)), 0);
        assert_eq!(stats.total, 3);
    }

    #[test]
    fn a_label_refresh_echo_is_not_counted_as_a_render() {
        let start = Instant::now();
        let mut stats = ZoneStats::default();
        stats.enter(start);
        assert!(stats.refresh(start));
        stats.enter(start);
        assert_eq!(stats.total, 1);
        assert!(!stats.refresh(start));
        stats.enter(start);
        assert_eq!(stats.total, 2);
    }

    #[test]
    fn tint_is_stable_and_differs_between_zones() {
        assert_eq!(tint("titlebar"), tint("titlebar"));
        assert_ne!(tint("titlebar"), tint("status_bar"));
    }

    #[gpui::test]
    fn off_records_nothing_and_on_counts_each_enter(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(enter("zone", cx).is_none());
            assert!(!is_enabled(cx));

            set_enabled(true, cx);
            assert!(enter("zone", cx).is_some());
            assert!(enter("zone", cx).is_some());
            let stats = &cx.global::<RenderProbe>().zones["zone"];
            assert_eq!(stats.total, 2);

            set_enabled(false, cx);
            assert!(enter("zone", cx).is_none());
            assert!(cx.global::<RenderProbe>().zones.is_empty());
        });
    }
}
