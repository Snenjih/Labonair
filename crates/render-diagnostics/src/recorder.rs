// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Sliding-window statistics of view renders.
//!
//! Pure data: the caller supplies timestamps as offsets from one epoch, so the
//! window arithmetic is testable without a clock or a window.

use std::collections::VecDeque;
use std::time::Duration;

/// Length of the sliding window the rates are computed over.
pub const WINDOW: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Sample {
    at: Duration,
    took: Duration,
    invalidated: bool,
}

struct ViewLog {
    view: &'static str,
    samples: VecDeque<Sample>,
    last: Duration,
}

/// What the overlay shows for one view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewStats {
    pub view: &'static str,
    /// Renders inside the window.
    pub renders: usize,
    /// Of those, the renders of a view that was invalidated (`notify` on it or
    /// a descendant) rather than redrawn along with the frame.
    pub invalidated: usize,
    /// Duration of the most recent render, even when it left the window.
    pub last: Duration,
    /// Mean duration of the renders inside the window; the last render when
    /// the window is empty.
    pub average: Duration,
}

/// Per-view render log. Views keep their row, in first-seen order, once
/// recorded so an idle view shows zero rates instead of vanishing.
#[derive(Default)]
pub struct RenderRecorder {
    views: Vec<ViewLog>,
}

impl RenderRecorder {
    pub fn record(&mut self, view: &'static str, at: Duration, took: Duration, invalidated: bool) {
        let log = match self.views.iter().position(|log| log.view == view) {
            Some(index) => &mut self.views[index],
            None => {
                self.views.push(ViewLog {
                    view,
                    samples: VecDeque::new(),
                    last: Duration::ZERO,
                });
                let last = self.views.len() - 1;
                &mut self.views[last]
            }
        };
        log.last = took;
        log.samples.push_back(Sample {
            at,
            took,
            invalidated,
        });
        prune(&mut log.samples, at);
    }

    /// Statistics at `now`; drops samples that left the window.
    pub fn snapshot(&mut self, now: Duration) -> Vec<ViewStats> {
        self.views
            .iter_mut()
            .map(|log| {
                prune(&mut log.samples, now);
                let renders = log.samples.len();
                let total: Duration = log.samples.iter().map(|sample| sample.took).sum();
                let average = u32::try_from(renders)
                    .ok()
                    .filter(|count| *count > 0)
                    .map_or(log.last, |count| total / count);
                ViewStats {
                    view: log.view,
                    renders,
                    invalidated: log.samples.iter().filter(|s| s.invalidated).count(),
                    last: log.last,
                    average,
                }
            })
            .collect()
    }

    /// Forgets every view and sample.
    pub fn reset(&mut self) {
        self.views.clear();
    }
}

fn prune(samples: &mut VecDeque<Sample>, now: Duration) {
    while samples
        .front()
        .is_some_and(|sample| now.saturating_sub(sample.at) >= WINDOW)
    {
        samples.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn counts_renders_and_invalidations_per_view() {
        let mut recorder = RenderRecorder::default();
        recorder.record("a", MS(0), MS(2), true);
        recorder.record("a", MS(10), MS(4), false);
        recorder.record("b", MS(20), MS(1), false);

        let stats = recorder.snapshot(MS(30));
        assert_eq!(stats.len(), 2);
        assert_eq!(
            (stats[0].view, stats[0].renders, stats[0].invalidated),
            ("a", 2, 1)
        );
        assert_eq!(
            (stats[1].view, stats[1].renders, stats[1].invalidated),
            ("b", 1, 0)
        );
    }

    #[test]
    fn reports_last_and_average_duration() {
        let mut recorder = RenderRecorder::default();
        recorder.record("a", MS(0), MS(2), false);
        recorder.record("a", MS(10), MS(6), false);

        let stats = recorder.snapshot(MS(20));
        assert_eq!(stats[0].last, MS(6));
        assert_eq!(stats[0].average, MS(4));
    }

    #[test]
    fn samples_leave_the_window_but_the_row_stays() {
        let mut recorder = RenderRecorder::default();
        recorder.record("a", MS(0), MS(2), true);
        recorder.record("a", MS(900), MS(4), true);

        let inside = recorder.snapshot(MS(999));
        assert_eq!(inside[0].renders, 2);

        let partly = recorder.snapshot(MS(1000));
        assert_eq!(
            partly[0].renders, 1,
            "the sample exactly one window old is gone"
        );

        let idle = recorder.snapshot(MS(5000));
        assert_eq!(idle.len(), 1);
        assert_eq!((idle[0].renders, idle[0].invalidated), (0, 0));
        assert_eq!(idle[0].last, MS(4));
        assert_eq!(
            idle[0].average,
            MS(4),
            "an empty window falls back to the last render"
        );
    }

    #[test]
    fn reset_forgets_every_view() {
        let mut recorder = RenderRecorder::default();
        recorder.record("a", MS(0), MS(2), false);
        recorder.reset();
        assert!(recorder.snapshot(MS(1)).is_empty());
    }

    #[test]
    fn views_keep_first_seen_order() {
        let mut recorder = RenderRecorder::default();
        recorder.record("b", MS(0), MS(1), false);
        recorder.record("a", MS(1), MS(1), false);
        recorder.record("b", MS(2), MS(1), false);
        let names: Vec<_> = recorder.snapshot(MS(3)).iter().map(|s| s.view).collect();
        assert_eq!(names, ["b", "a"]);
    }
}
