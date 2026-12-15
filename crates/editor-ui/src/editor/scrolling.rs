// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Viewport scrolling, wheel motion, font zoom and folding.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FoldMarker {
    pub(super) range: FoldRange,
    pub(super) folded: bool,
}

pub(super) fn fold_ranges_from_symbols(
    symbols: &[labonair_editor::DocumentSymbol],
    snapshot: &labonair_editor::BufferSnapshot,
) -> Vec<FoldRange> {
    let mut ranges = symbols
        .iter()
        .filter_map(|symbol| {
            let end_line = snapshot
                .byte_to_position(symbol.range.end.min(snapshot.byte_len()))
                .line;
            FoldRange::new(symbol.line, end_line)
        })
        .collect::<Vec<_>>();
    ranges.sort_by_key(|range| (range.start_line, range.end_line));
    ranges.dedup();
    ranges
}

pub(super) fn fold_ranges_from_lsp(
    ranges: &[FoldingRange],
    snapshot: &labonair_editor::BufferSnapshot,
) -> Vec<FoldRange> {
    let line_count = snapshot.line_count();
    let mut ranges = ranges
        .iter()
        .filter(|range| range.start_line < line_count && range.end_line < line_count)
        .filter_map(|range| FoldRange::new(range.start_line, range.end_line))
        .collect::<Vec<_>>();
    ranges.sort_by_key(|range| (range.start_line, range.end_line));
    ranges.dedup();
    ranges
}

pub(super) fn fold_candidates(
    server_ranges: &[FoldRange],
    symbols: &[labonair_editor::DocumentSymbol],
    syntax_ranges: &[FoldRange],
    snapshot: &labonair_editor::BufferSnapshot,
) -> Vec<FoldRange> {
    if server_ranges.is_empty() {
        let mut ranges = fold_ranges_from_symbols(symbols, snapshot);
        ranges.extend_from_slice(syntax_ranges);
        ranges.sort_by_key(|range| (range.start_line, range.end_line));
        ranges.dedup();
        ranges
    } else {
        server_ranges.to_vec()
    }
}

pub(super) fn fold_marker_for_line(
    candidates: &[FoldRange],
    folds: &[FoldRange],
    line: usize,
) -> Option<FoldMarker> {
    candidates
        .iter()
        .copied()
        .filter(|range| range.start_line == line)
        .max_by_key(|range| range.end_line)
        .map(|range| FoldMarker {
            folded: folds.contains(&range),
            range,
        })
}

pub(super) fn fold_range_for_cursor(candidates: &[FoldRange], line: usize) -> Option<FoldRange> {
    candidates
        .iter()
        .copied()
        .filter(|range| range.start_line <= line && line <= range.end_line)
        .min_by_key(|range| range.end_line.saturating_sub(range.start_line))
}

pub(super) fn fold_contains(outer: FoldRange, inner: FoldRange) -> bool {
    outer != inner && outer.start_line <= inner.start_line && outer.end_line >= inner.end_line
}

pub(super) fn fold_ranges_within(candidates: &[FoldRange], outer: FoldRange) -> Vec<FoldRange> {
    candidates
        .iter()
        .copied()
        .filter(|range| *range == outer || fold_contains(outer, *range))
        .collect()
}

pub(super) fn fold_ranges_at_level(candidates: &[FoldRange], level: u8) -> Vec<FoldRange> {
    candidates
        .iter()
        .copied()
        .filter(|range| {
            let depth = candidates
                .iter()
                .copied()
                .filter(|outer| fold_contains(*outer, *range))
                .count();
            depth + 1 == usize::from(level)
        })
        .collect()
}

pub(super) fn toggle_fold(folds: &mut Vec<FoldRange>, target: FoldRange) -> bool {
    if let Some(index) = folds.iter().position(|range| *range == target) {
        folds.remove(index);
        false
    } else {
        folds.push(target);
        folds.sort_by_key(|range| (range.start_line, range.end_line));
        true
    }
}

pub(super) fn font_zoom_steps(remainder: &mut f32, delta: f32) -> i32 {
    if !delta.is_finite() || delta == 0.0 {
        return 0;
    }
    let accumulated = if *remainder * delta < 0.0 {
        delta
    } else {
        *remainder + delta
    };
    let whole = accumulated.trunc();
    let steps = (whole as i32).clamp(-8, 8);
    *remainder = if steps == whole as i32 {
        accumulated - whole
    } else {
        0.0
    };
    steps
}

pub(super) fn should_zoom_font_on_scroll(
    enabled: bool,
    platform_modifier: bool,
    control_modifier: bool,
) -> bool {
    enabled && (platform_modifier || control_modifier)
}

pub(super) fn scroll_wheel_pixel_delta(
    delta_lines: f32,
    fast: bool,
    sensitivity: f32,
    fast_sensitivity: f32,
    line_height: f32,
) -> f32 {
    if !delta_lines.is_finite() || !line_height.is_finite() || line_height <= 0.0 {
        return 0.0;
    }
    let scale = if fast { fast_sensitivity } else { sensitivity };
    let limit = if fast { 32.0 } else { 8.0 };
    (delta_lines * scale).clamp(-limit, limit) * line_height
}

/// Keep discrete wheel input from jumping the viewport by a whole row at once.
/// High-resolution trackpad events bypass this easing and keep their raw pixel
/// displacement. Exponential decay over `dt` seconds keeps the speed
/// independent of the frame rate.
pub(super) fn eased_scroll_step(remaining: f32, dt: f32) -> f32 {
    if !remaining.is_finite() || remaining == 0.0 {
        return 0.0;
    }
    if remaining.abs() <= 0.75 {
        remaining
    } else {
        remaining * (1.0 - (-dt / 0.06).exp())
    }
}

pub(super) fn cursor_scroll_top(
    scroll_top: usize,
    line: usize,
    rows: usize,
    margin: usize,
) -> usize {
    let rows = rows.max(1);
    let margin = margin.min(rows.saturating_sub(1) / 2);
    if line < scroll_top.saturating_add(margin) {
        line.saturating_sub(margin)
    } else if line.saturating_add(margin) >= scroll_top.saturating_add(rows) {
        line.saturating_add(margin)
            .saturating_add(1)
            .saturating_sub(rows)
    } else {
        scroll_top
    }
}

impl EditorView {
    pub(super) fn visible_rows(&self) -> usize {
        let h = self
            .bounds
            .map(|b| f32::from(b.size.height))
            .unwrap_or(600.0);
        ((h / self.metrics.1).floor() as usize).max(1)
    }

    pub(super) fn clamp_scroll(&mut self) {
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        self.display_layout(&snapshot, config);
        let saved_scroll_top = self.scroll_top;
        let saved_visual_top = self.scroll_visual_top;
        let visible_rows = self.visible_rows().max(1);
        let layout = self.display_layout(&snapshot, config);
        let (max_line_width, max_visual_top, visual_top, top_line) = {
            let max_visual_top = if config.scroll_beyond_last_line {
                layout.total_rows.saturating_sub(1)
            } else {
                layout.total_rows.saturating_sub(visible_rows)
            };
            let visual_top = saved_visual_top
                .unwrap_or_else(|| layout.logical_line_to_visual_row(saved_scroll_top));
            let visual_top = visual_top.min(max_visual_top);
            let top_line = layout.display_to_position(visual_top, 0).map_or_else(
                || snapshot.line_count().saturating_sub(1),
                |position| position.line,
            );
            (layout.max_line_width, max_visual_top, visual_top, top_line)
        };
        let previous_scroll_top = self.scroll_top;
        let previous_visual_top = self.scroll_visual_top;
        self.scroll_top = top_line;
        self.scroll_visual_top = previous_visual_top.map(|_| visual_top);
        if self.scroll_top != previous_scroll_top
            || self.scroll_visual_top != previous_visual_top
            || (visual_top == 0 && self.scroll_offset_y < 0.0)
            || (visual_top == max_visual_top && self.scroll_offset_y > 0.0)
        {
            self.scroll_offset_y = 0.0;
        }
        let max_left = if config.wrap_columns.is_none() {
            max_line_width.saturating_sub(self.content_width_columns())
        } else {
            0
        };
        self.scroll_left = self.scroll_left.min(max_left);
    }

    pub(super) fn ensure_cursor_visible(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        self.display_layout(&snapshot, config);
        let saved_scroll_top = self.scroll_top;
        let saved_visual_top = self.scroll_visual_top;
        let cursor = self.doc.cursor;
        let rows = self.visible_rows();
        let margin = self.prefs.vertical_scroll_margin();
        let layout = self.display_layout(&snapshot, config);
        let (old_visual_top, next_visual_top, next_line) = {
            let old_visual_top = saved_visual_top
                .unwrap_or_else(|| layout.logical_line_to_visual_row(saved_scroll_top));
            let cursor_row = layout
                .position_to_display(cursor)
                .map_or(old_visual_top, |(row, _)| row);
            let max_visual_top = if config.scroll_beyond_last_line {
                layout.total_rows.saturating_sub(1)
            } else {
                layout.total_rows.saturating_sub(rows.max(1))
            };
            let next_visual_top =
                cursor_scroll_top(old_visual_top, cursor_row, rows, margin).min(max_visual_top);
            let next_line = layout.display_to_position(next_visual_top, 0).map_or_else(
                || snapshot.line_count().saturating_sub(1),
                |position| position.line,
            );
            (old_visual_top, next_visual_top, next_line)
        };
        let old_scroll_top = self.scroll_top;
        let changed = old_visual_top != next_visual_top || old_scroll_top != next_line;
        if changed {
            self.scroll_visual_top = Some(next_visual_top);
            self.scroll_top = next_line;
            self.scroll_offset_y = 0.0;
        }
        self.clamp_scroll();
        if changed {
            self.schedule_inlay_hints(self.prefs.inlay_scroll_debounce_ms(), cx);
        }
        self.schedule_git_blame(cx);
    }

    pub(super) fn scroll_by_pixels(&mut self, delta: f32, cx: &mut Context<Self>) {
        if !delta.is_finite() || delta == 0.0 {
            return;
        }
        let line_height = self.metrics.1.max(1.0);
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        let saved_scroll_top = self.scroll_top;
        let saved_visual_top = self.scroll_visual_top;
        let visible_rows = self.visible_rows().max(1);
        let previous_offset = self.scroll_offset_y;
        let next_offset = (previous_offset + delta).clamp(-line_height * 8.0, line_height * 32.0);
        // floor keeps the remainder in [0, line_height) so the row above is
        // never left as an unpainted gap when scrolling up.
        let whole_rows = (next_offset / line_height).floor() as isize;
        let layout = self.display_layout(&snapshot, config);
        let max_visual_top = if config.scroll_beyond_last_line {
            layout.total_rows.saturating_sub(1)
        } else {
            layout.total_rows.saturating_sub(visible_rows)
        };
        let previous_visual_top = saved_visual_top
            .unwrap_or_else(|| layout.logical_line_to_visual_row(saved_scroll_top))
            .min(max_visual_top);
        let next_visual_top =
            (previous_visual_top as isize + whole_rows).clamp(0, max_visual_top as isize) as usize;
        let moved_rows = next_visual_top as isize - previous_visual_top as isize;
        let next_line = (moved_rows != 0).then(|| {
            layout.display_to_position(next_visual_top, 0).map_or_else(
                || snapshot.line_count().saturating_sub(1),
                |position| position.line,
            )
        });
        self.scroll_offset_y = next_offset;
        if let Some(next_line) = next_line {
            self.scroll_visual_top = Some(next_visual_top);
            self.scroll_top = next_line;
            self.scroll_offset_y -= moved_rows as f32 * line_height;
            self.schedule_inlay_hints(self.prefs.inlay_scroll_debounce_ms(), cx);
        }

        if (next_visual_top == 0 && self.scroll_offset_y < 0.0)
            || (next_visual_top == max_visual_top && self.scroll_offset_y > 0.0)
        {
            self.scroll_offset_y = 0.0;
        }
        if moved_rows != 0 || self.scroll_offset_y != previous_offset {
            cx.notify();
        }
    }

    pub(super) fn scroll_by_wheel_pixels(
        &mut self,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !delta.is_finite() || delta == 0.0 {
            return;
        }
        let max_pending = self.metrics.1.max(1.0) * 32.0;
        self.scroll_animation_remaining_y =
            (self.scroll_animation_remaining_y + delta).clamp(-max_pending, max_pending);
        if self.scroll_animation_last_frame.is_none() {
            self.scroll_animation_last_frame = Some(std::time::Instant::now());
            self.schedule_wheel_animation_frame(window, cx);
        }
    }

    /// Advance the wheel easing once per display frame (vsync-driven, with
    /// time-based decay so the speed does not depend on the frame rate).
    pub(super) fn schedule_wheel_animation_frame(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        window.on_next_frame(move |window, cx| {
            view.update(cx, |this, cx| {
                let now = std::time::Instant::now();
                let dt = this
                    .scroll_animation_last_frame
                    .map_or(0.016, |last| now.duration_since(last).as_secs_f32())
                    .clamp(0.001, 0.05);
                this.scroll_animation_last_frame = Some(now);
                let step = eased_scroll_step(this.scroll_animation_remaining_y, dt);
                let before = (
                    this.scroll_top,
                    this.scroll_visual_top,
                    this.scroll_offset_y,
                );
                this.scroll_by_pixels(step, cx);
                this.scroll_animation_remaining_y -= step;
                let moved = before
                    != (
                        this.scroll_top,
                        this.scroll_visual_top,
                        this.scroll_offset_y,
                    );
                if moved && this.scroll_animation_remaining_y.abs() >= 0.25 {
                    this.schedule_wheel_animation_frame(window, cx);
                } else {
                    let residual = this.scroll_animation_remaining_y;
                    if moved && residual != 0.0 {
                        this.scroll_by_pixels(residual, cx);
                    }
                    this.scroll_animation_remaining_y = 0.0;
                    this.scroll_animation_last_frame = None;
                }
            });
        });
    }

    pub(super) fn scroll_to_visual_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        self.display_layout(&snapshot, config);
        let saved_scroll_top = self.scroll_top;
        let saved_visual_top = self.scroll_visual_top;
        let visible_rows = self.visible_rows().max(1);
        let previous_offset = self.scroll_offset_y;
        let layout = self.display_layout(&snapshot, config);
        let max_visual_top = if config.scroll_beyond_last_line {
            layout.total_rows.saturating_sub(1)
        } else {
            layout.total_rows.saturating_sub(visible_rows)
        };
        let next_visual_top = row.min(max_visual_top);
        let next = layout
            .display_to_position(next_visual_top, 0)
            .map(|position| position.line)
            .unwrap_or_else(|| snapshot.line_count().saturating_sub(1));
        let previous_visual_top = saved_visual_top
            .unwrap_or_else(|| layout.logical_line_to_visual_row(saved_scroll_top))
            .min(max_visual_top);
        self.scroll_visual_top = Some(next_visual_top);
        self.scroll_top = next;
        self.scroll_offset_y = 0.0;
        if next_visual_top != previous_visual_top || previous_offset != 0.0 {
            self.clamp_scroll();
            self.schedule_inlay_hints(self.prefs.inlay_scroll_debounce_ms(), cx);
            cx.notify();
        }
    }

    pub(super) fn set_scrollbar_position(
        &mut self,
        axis: ScrollbarAxis,
        pointer: f32,
        track_start: f32,
        geometry: ScrollbarGeometry,
        cx: &mut Context<Self>,
    ) {
        let next = scrollbar_scroll_from_pointer(pointer, track_start, geometry);
        match axis {
            ScrollbarAxis::Vertical => self.scroll_to_visual_row(next, cx),
            ScrollbarAxis::Horizontal => {
                if next != self.scroll_left {
                    self.scroll_left = next;
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn toggle_fold_range(&mut self, range: FoldRange, cx: &mut Context<Self>) {
        let _expanded = !toggle_fold(&mut self.folds, range);
        self.clamp_scroll();
        cx.notify();
    }

    pub(super) fn execute_fold_command(
        &mut self,
        command: EditorUiCommand,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.doc.snapshot();
        let symbols = self.symbols_for_snapshot(&snapshot);
        let syntax_ranges = self.syntax_folding_ranges_for_snapshot(&snapshot);
        let candidates = fold_candidates(
            &self.server_fold_ranges,
            &symbols,
            &syntax_ranges,
            &snapshot,
        );
        let before = self.folds.clone();
        match command {
            EditorUiCommand::Fold => {
                let Some(range) = fold_range_for_cursor(&candidates, self.doc.cursor.line) else {
                    return;
                };
                self.toggle_fold_range(range, cx);
                return;
            }
            EditorUiCommand::FoldAll => self.folds = candidates,
            EditorUiCommand::FoldAtLevel(level) => {
                self.folds = fold_ranges_at_level(&candidates, level)
            }
            EditorUiCommand::FoldRecursive => {
                let Some(outer) = fold_range_for_cursor(&candidates, self.doc.cursor.line) else {
                    return;
                };
                self.folds.extend(fold_ranges_within(&candidates, outer));
                self.folds
                    .sort_by_key(|range| (range.start_line, range.end_line));
                self.folds.dedup();
            }
            EditorUiCommand::UnfoldAll => self.folds.clear(),
            EditorUiCommand::UnfoldLines => {
                let line_ranges = self
                    .doc
                    .selection_set()
                    .ranges(&snapshot)
                    .into_iter()
                    .map(|range| {
                        let start = snapshot.byte_to_position(range.start).line;
                        let mut end = snapshot.byte_to_position(range.end).line;
                        let end_position = snapshot.byte_to_position(range.end);
                        if !range.is_empty() && end > start && end_position.column == 0 {
                            end -= 1;
                        }
                        (start, end)
                    })
                    .collect::<Vec<_>>();
                self.folds.retain(|fold| {
                    !line_ranges
                        .iter()
                        .any(|(start, end)| fold.start_line <= *end && fold.end_line >= *start)
                });
            }
            EditorUiCommand::UnfoldRecursive => {
                let line = self.doc.cursor.line;
                if let Some(outer) = fold_range_for_cursor(&candidates, line) {
                    self.folds
                        .retain(|fold| !(*fold == outer || fold_contains(outer, *fold)));
                } else {
                    self.folds
                        .retain(|fold| !(fold.start_line <= line && line <= fold.end_line));
                }
            }
            _ => return,
        }
        if self.folds != before {
            self.clamp_scroll();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[test]
    fn cursor_scroll_margin_keeps_lines_away_from_viewport_edges() {
        assert_eq!(cursor_scroll_top(10, 10, 10, 3), 7);
        assert_eq!(cursor_scroll_top(10, 19, 10, 3), 13);
        assert_eq!(cursor_scroll_top(10, 15, 10, 3), 10);
    }

    #[test]
    fn cursor_scroll_margin_shrinks_for_short_viewports() {
        assert_eq!(cursor_scroll_top(0, 1, 2, 3), 0);
        assert_eq!(cursor_scroll_top(0, 2, 3, 3), 1);
        assert_eq!(cursor_scroll_top(0, 0, 1, 3), 0);
    }

    #[test]
    fn cursor_scroll_margin_saturates_near_document_limits() {
        assert_eq!(cursor_scroll_top(0, 0, 8, 3), 0);
        assert_eq!(
            cursor_scroll_top(usize::MAX - 2, usize::MAX, 8, 3),
            usize::MAX - 8
        );
    }

    #[test]
    fn font_zoom_accumulates_trackpad_deltas_and_resets_on_direction_change() {
        let mut remainder = 0.0;
        assert_eq!(font_zoom_steps(&mut remainder, 0.4), 0);
        assert_eq!(font_zoom_steps(&mut remainder, 0.7), 1);
        assert!((remainder - 0.1).abs() < f32::EPSILON * 4.0);

        assert_eq!(font_zoom_steps(&mut remainder, -0.8), 0);
        assert_eq!(font_zoom_steps(&mut remainder, -0.4), -1);
        assert!((remainder + 0.2).abs() < f32::EPSILON * 4.0);
        assert_eq!(font_zoom_steps(&mut remainder, f32::NAN), 0);
        assert_eq!(font_zoom_steps(&mut remainder, 12.0), 8);
        assert_eq!(remainder, 0.0);
    }

    #[test]
    fn modifier_wheel_zoom_requires_its_editor_preference() {
        assert!(!should_zoom_font_on_scroll(false, true, false));
        assert!(!should_zoom_font_on_scroll(false, false, true));
        assert!(!should_zoom_font_on_scroll(true, false, false));
        assert!(should_zoom_font_on_scroll(true, true, false));
        assert!(should_zoom_font_on_scroll(true, false, true));
    }

    #[test]
    fn wheel_scrolling_keeps_fractional_pixels_and_bounds_fast_motion() {
        assert_eq!(scroll_wheel_pixel_delta(0.4, false, 1.0, 4.0, 20.0), 8.0);
        assert_eq!(scroll_wheel_pixel_delta(0.4, true, 1.0, 4.0, 20.0), 32.0);
        assert_eq!(scroll_wheel_pixel_delta(0.4, false, 2.0, 4.0, 20.0), 16.0);
        assert_eq!(scroll_wheel_pixel_delta(100.0, true, 1.0, 4.0, 20.0), 640.0);
        assert_eq!(
            scroll_wheel_pixel_delta(f32::NAN, false, 1.0, 4.0, 20.0),
            0.0
        );
    }

    #[test]
    fn discrete_wheel_motion_eases_in_small_frame_steps() {
        assert_eq!(eased_scroll_step(0.5, 0.016), 0.5);
        assert_eq!(eased_scroll_step(-0.5, 0.016), -0.5);
        let step = eased_scroll_step(100.0, 0.016);
        assert!(step > 0.0 && step < 100.0);
        assert!(eased_scroll_step(100.0, 0.032) > step);
        assert_eq!(eased_scroll_step(f32::NAN, 0.016), 0.0);
    }

    #[test]
    fn fold_toggle_is_idempotent_and_keeps_ranges_ordered() {
        let first = FoldRange::new(8, 12).expect("valid fold");
        let second = FoldRange::new(2, 5).expect("valid fold");
        let mut folds = Vec::new();
        assert!(toggle_fold(&mut folds, first));
        assert!(toggle_fold(&mut folds, second));
        assert_eq!(folds, vec![second, first]);
        assert!(!toggle_fold(&mut folds, first));
        assert_eq!(folds, vec![second]);
        assert!(toggle_fold(&mut folds, first));
        assert_eq!(folds, vec![second, first]);
    }

    #[test]
    fn fold_levels_follow_symbol_nesting_and_cursor_lookup_prefers_inner_ranges() {
        let outer = FoldRange::new(0, 10).expect("outer fold");
        let middle = FoldRange::new(2, 8).expect("middle fold");
        let inner = FoldRange::new(4, 5).expect("inner fold");
        let sibling = FoldRange::new(12, 14).expect("sibling fold");
        let candidates = vec![outer, middle, inner, sibling];

        assert_eq!(fold_ranges_at_level(&candidates, 1), vec![outer, sibling]);
        assert_eq!(fold_ranges_at_level(&candidates, 2), vec![middle]);
        assert_eq!(fold_ranges_at_level(&candidates, 3), vec![inner]);
        assert_eq!(fold_range_for_cursor(&candidates, 4), Some(inner));
        assert_eq!(
            fold_ranges_within(&candidates, outer),
            vec![outer, middle, inner]
        );
    }

    #[test]
    fn lsp_fold_ranges_are_validated_and_fall_back_to_symbols() {
        let snapshot = labonair_editor::EditorBuffer::from_text("abc\ndef\nghi").snapshot();
        let server_ranges = fold_ranges_from_lsp(
            &[
                FoldingRange {
                    start_line: 1,
                    end_line: 2,
                    kind: Some("region".into()),
                },
                FoldingRange {
                    start_line: 1,
                    end_line: 2,
                    kind: None,
                },
                FoldingRange {
                    start_line: 2,
                    end_line: 1,
                    kind: None,
                },
                FoldingRange {
                    start_line: 0,
                    end_line: 3,
                    kind: None,
                },
            ],
            &snapshot,
        );
        let server_range = FoldRange::new(1, 2).expect("valid server range");
        assert_eq!(server_ranges, vec![server_range]);

        let symbol_range = FoldRange::new(0, 2).expect("valid symbol range");
        let symbols = vec![labonair_editor::DocumentSymbol {
            name: "section".into(),
            kind: labonair_editor::symbols::SymbolKind::Function,
            line: 0,
            range: TextRange::new(0, 8),
            name_range: TextRange::new(0, 3),
        }];
        let syntax_range = FoldRange::new(1, 2).expect("valid syntax range");
        assert_eq!(
            fold_candidates(&[], &symbols, &[syntax_range], &snapshot),
            vec![symbol_range, syntax_range]
        );
        assert_eq!(
            fold_candidates(&server_ranges, &symbols, &[syntax_range], &snapshot),
            vec![server_range]
        );
    }

    #[gpui::test]
    fn lsp_folding_response_updates_editor_fold_candidates(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "a\nb\nc", 1);
                this.lsp.folding_ranges_request_serial = Some(9);
                this.apply_language_service_response(
                    Ok(LanguageServiceResponse::FoldingRanges(vec![FoldingRange {
                        start_line: 0,
                        end_line: 2,
                        kind: Some("region".into()),
                    }])),
                    LanguageServiceRequestSlot::FoldingRanges,
                    cx,
                );
                assert_eq!(
                    this.server_fold_ranges,
                    vec![FoldRange::new(0, 2).expect("fold range")]
                );
                assert!(this.is_current_language_service_request(
                    LanguageServiceRequestSlot::FoldingRanges,
                    9,
                    None,
                ));
                this.lsp.folding_ranges_request_serial = Some(10);
                assert!(!this.is_current_language_service_request(
                    LanguageServiceRequestSlot::FoldingRanges,
                    9,
                    None,
                ));
            });
        });
    }

    #[gpui::test]
    fn unfold_all_command_clears_editor_owned_fold_state(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.folds = vec![FoldRange::new(1, 3).expect("fold")];
                assert!(
                    this.dispatch_registered_command(labonair_editor::command_ids::UNFOLD_ALL, cx)
                );
                assert!(this.folds.is_empty());
            });
        });
    }
}
