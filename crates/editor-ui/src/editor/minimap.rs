// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The minimap: its geometry and drag state, the line markers and occurrence slots it paints, and its render.

use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct EditorMinimapDrag {
    pub(super) total_rows: usize,
    pub(super) viewport_rows: usize,
}

#[derive(Clone, Copy)]
struct MinimapQuad {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: gpui::Hsla,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MinimapLineMarkers {
    pub(super) cursor: bool,
    pub(super) selection: bool,
    pub(super) search: bool,
    pub(super) selected_text_occurrence: bool,
    pub(super) selected_symbol_occurrence: bool,
    pub(super) diagnostic: Option<labonair_editor::language_services::DiagnosticSeverity>,
    pub(super) git: Option<GitHunkStatus>,
}

#[derive(Clone, Debug)]
pub(super) struct MinimapOccurrenceCache {
    pub(super) revision: Revision,
    pub(super) line_count: usize,
    pub(super) slot_count: usize,
    pub(super) selected_text: Option<String>,
    pub(super) symbol: Option<String>,
    pub(super) selected_text_slots: Vec<usize>,
    pub(super) symbol_slots: Vec<usize>,
}

pub(super) fn minimap_slot(line: usize, line_count: usize, slot_count: usize) -> Option<usize> {
    if line_count == 0 || slot_count == 0 || line >= line_count {
        return None;
    }
    Some((line.saturating_mul(slot_count) / line_count).min(slot_count - 1))
}

pub(super) fn mark_minimap_line_range(
    markers: &mut [MinimapLineMarkers],
    line_count: usize,
    start_line: usize,
    end_line: usize,
    mut mark: impl FnMut(&mut MinimapLineMarkers),
) {
    if markers.is_empty() || line_count == 0 || start_line >= line_count {
        return;
    }
    let start = minimap_slot(start_line, line_count, markers.len());
    let end = minimap_slot(end_line.min(line_count - 1), line_count, markers.len());
    if let (Some(start), Some(end)) = (start, end) {
        for marker in &mut markers[start..=end] {
            mark(marker);
        }
    }
}

pub(super) const MINIMAP_LINE_PX: f32 = 3.0;
pub(super) const MINIMAP_CHAR_PX: f32 = 2.0;

/// Geometry of the code-pixel minimap. Every source line is `MINIMAP_LINE_PX`
/// tall; when the document is taller than the track the content scrolls
/// proportionally with the editor (VS Code style) instead of being squeezed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MinimapLayout {
    pub(super) content: f32,
    pub(super) scroll: f32,
    pub(super) thumb_top: f32,
    pub(super) thumb_len: f32,
}

pub(super) fn minimap_layout(
    line_count: usize,
    total_rows: usize,
    viewport_rows: usize,
    top_row: f32,
    track: f32,
) -> MinimapLayout {
    let content = line_count as f32 * MINIMAP_LINE_PX;
    let max_top = total_rows.saturating_sub(viewport_rows) as f32;
    let fraction = if max_top > 0.0 {
        (top_row / max_top).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scroll = (content - track).max(0.0) * fraction;
    let scale = content / total_rows.max(1) as f32;
    let thumb_len = (viewport_rows as f32 * scale).clamp(8.0, track.max(8.0));
    let thumb_top = (top_row * scale - scroll).clamp(0.0, (track - thumb_len).max(0.0));
    MinimapLayout {
        content,
        scroll,
        thumb_top,
        thumb_len,
    }
}

/// Top visual row that centres the viewport on `pointer` (relative to the track top).
pub(super) fn minimap_scroll_from_pointer(
    pointer: f32,
    layout: MinimapLayout,
    total_rows: usize,
    viewport_rows: usize,
) -> usize {
    if layout.content <= 0.0 || total_rows <= viewport_rows {
        return 0;
    }
    let center_row = (pointer + layout.scroll) / layout.content * total_rows as f32;
    (center_row - viewport_rows as f32 / 2.0)
        .clamp(0.0, total_rows.saturating_sub(viewport_rows) as f32)
        .round() as usize
}

pub(super) fn find_minimap_occurrence_slots(
    snapshot: &labonair_editor::BufferSnapshot,
    line_count: usize,
    slot_count: usize,
    text: &str,
    whole_word: bool,
) -> Vec<usize> {
    if text.is_empty() || text.len() > 256 {
        return Vec::new();
    }
    let query = SearchQuery::new(
        text,
        SearchOptions {
            case_sensitive: true,
            smart_case: false,
            whole_word,
            ..Default::default()
        },
    );
    let Ok(found) = find(snapshot, &query) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    found
        .matches
        .into_iter()
        .filter_map(|matched| minimap_slot(matched.start.line, line_count, slot_count))
        .filter(|slot| seen.insert(*slot))
        .collect()
}

pub(super) fn minimap_policy_visible(
    visibility: EditorMinimapVisibility,
    display_in: EditorMinimapDisplayIn,
    editor_focused: bool,
    overflowing: bool,
) -> bool {
    let visibility_allows = match visibility {
        EditorMinimapVisibility::Never => false,
        EditorMinimapVisibility::Auto => overflowing,
        EditorMinimapVisibility::Always => true,
    };
    visibility_allows && (display_in == EditorMinimapDisplayIn::All || editor_focused)
}

pub(super) fn minimap_width_pixels(max_width_columns: u32) -> f32 {
    (max_width_columns.clamp(20, 160) as f32 * 3.0).clamp(76.0, 320.0)
}

impl EditorView {
    pub(super) fn minimap_occurrence_slots(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
        line_count: usize,
        slot_count: usize,
        selected_text: Option<String>,
        symbol: Option<String>,
    ) -> (Vec<usize>, Vec<usize>) {
        let cached = self.minimap_occurrence_cache.as_ref().is_some_and(|cache| {
            cache.revision == snapshot.revision()
                && cache.line_count == line_count
                && cache.slot_count == slot_count
                && cache.selected_text == selected_text
                && cache.symbol == symbol
        });
        if !cached {
            let selected_text_slots = selected_text.as_deref().map_or_else(Vec::new, |text| {
                find_minimap_occurrence_slots(snapshot, line_count, slot_count, text, false)
            });
            let symbol_slots = symbol.as_deref().map_or_else(Vec::new, |text| {
                find_minimap_occurrence_slots(snapshot, line_count, slot_count, text, true)
            });
            self.minimap_occurrence_cache = Some(MinimapOccurrenceCache {
                revision: snapshot.revision(),
                line_count,
                slot_count,
                selected_text,
                symbol,
                selected_text_slots,
                symbol_slots,
            });
        }
        self.minimap_occurrence_cache
            .as_ref()
            .map(|cache| {
                (
                    cache.selected_text_slots.clone(),
                    cache.symbol_slots.clone(),
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn render_minimap(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
        display: &labonair_editor::DisplaySnapshot,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line_count = snapshot.line_count().max(1);
        let height = self
            .bounds
            .map(|bounds| f32::from(bounds.size.height))
            .unwrap_or(480.0);
        let track_length = (height - 16.0).max(1.0);
        let slot_count = line_count;
        let selection_ranges = self.doc.selection_set().ranges(snapshot);
        let selected_text = selection_ranges
            .iter()
            .find(|range| !range.is_empty())
            .map(|range| snapshot.text_range(*range))
            .filter(|text| !text.is_empty() && text.len() <= 256);
        let symbol = symbol_at_position(snapshot, self.doc.cursor);
        let (selected_text_slots, symbol_slots) =
            self.minimap_occurrence_slots(snapshot, line_count, slot_count, selected_text, symbol);
        let mut markers = vec![MinimapLineMarkers::default(); slot_count];
        mark_minimap_line_range(
            &mut markers,
            line_count,
            self.doc.cursor.line,
            self.doc.cursor.line,
            |marker| marker.cursor = true,
        );
        for range in selection_ranges {
            if range.is_empty() {
                continue;
            }
            mark_minimap_line_range(
                &mut markers,
                line_count,
                snapshot.byte_to_position(range.start).line,
                snapshot.byte_to_position(range.end).line,
                |marker| marker.selection = true,
            );
        }
        for slot in selected_text_slots {
            markers[slot].selected_text_occurrence = true;
        }
        for slot in symbol_slots {
            markers[slot].selected_symbol_occurrence = true;
        }
        if let Some(search) = &self.find.search {
            for matched in &search.matches {
                mark_minimap_line_range(
                    &mut markers,
                    line_count,
                    matched.start.line,
                    matched.end.line,
                    |marker| marker.search = true,
                );
            }
        }
        let language_state = self.lsp.state.snapshot();
        if self.diagnostics_enabled()
            && language_state.version == DocumentVersion::from_revision(self.editor_revision())
        {
            for diagnostic in language_state.diagnostics {
                mark_minimap_line_range(
                    &mut markers,
                    line_count,
                    diagnostic.range.start.line,
                    diagnostic.range.end.line,
                    |marker| {
                        marker.diagnostic =
                            Some(marker.diagnostic.map_or(diagnostic.severity, |current| {
                                current.min(diagnostic.severity)
                            }));
                    },
                );
            }
        }
        if self.git_snapshot_is_current(&self.git.gutter) {
            for hunk in &self.git.gutter.hunks {
                if hunk.changed_lines.is_empty() {
                    let line = hunk.new_start.saturating_sub(1) as usize;
                    mark_minimap_line_range(&mut markers, line_count, line, line, |marker| {
                        marker.git = Some(hunk.status)
                    });
                } else {
                    for line in &hunk.changed_lines {
                        mark_minimap_line_range(&mut markers, line_count, *line, *line, |marker| {
                            marker.git = Some(hunk.status)
                        });
                    }
                }
            }
        }
        let show_current_line = match self.prefs.minimap_current_line_highlight() {
            EditorMinimapCurrentLineHighlight::Inherit => self.prefs.highlight_current_line(),
            EditorMinimapCurrentLineHighlight::Always => true,
            EditorMinimapCurrentLineHighlight::Never => false,
        };
        let minimap_width = minimap_width_pixels(self.prefs.minimap_max_width_columns());
        let content_width = (minimap_width - 20.0).max(12.0);
        let layout = minimap_layout(
            line_count,
            display.total_rows,
            display.viewport.height_rows,
            display.viewport.top_row as f32 + self.scroll_offset_y / self.metrics.1.max(1.0),
            track_length,
        );
        let editor_palette = {
            let theme = self.theme.read(cx);
            EditorPalette::resolve(theme.editor_theme(), theme)
        };
        let first_line = (layout.scroll / MINIMAP_LINE_PX).floor() as usize;
        let last_line =
            (((layout.scroll + track_length) / MINIMAP_LINE_PX).ceil() as usize).min(line_count);
        let max_cols = (content_width / MINIMAP_CHAR_PX) as usize;
        let mut quads = Vec::<MinimapQuad>::new();
        for (line, marker) in markers.iter().enumerate().take(last_line).skip(first_line) {
            let y = line as f32 * MINIMAP_LINE_PX - layout.scroll;
            let mut tint = |color: gpui::Hsla| {
                quads.push(MinimapQuad {
                    x: 0.0,
                    y,
                    width: minimap_width,
                    height: MINIMAP_LINE_PX,
                    color,
                });
            };
            if marker.cursor && show_current_line {
                tint(palette.accent.opacity(0.14));
            }
            if marker.selection {
                tint(palette.selected_accent.opacity(0.28));
            }
            if marker.selected_text_occurrence {
                tint(palette.selected_accent.opacity(0.2));
            }
            if marker.selected_symbol_occurrence {
                tint(palette.accent.opacity(0.2));
            }
            if marker.search {
                tint(palette.info.opacity(0.35));
            }
            let mut col = 0usize;
            for run in self.syntax.line_runs(snapshot, line) {
                let color = run
                    .kind
                    .map_or(palette.muted, |kind| editor_palette.color(kind))
                    .opacity(0.8);
                let mut block: Option<usize> = None;
                for ch in run.text.chars().take(max_cols.saturating_sub(col)) {
                    if ch.is_whitespace() {
                        if let Some(start) = block.take() {
                            quads.push(MinimapQuad {
                                x: 10.0 + start as f32 * MINIMAP_CHAR_PX,
                                y: y + 0.5,
                                width: (col - start) as f32 * MINIMAP_CHAR_PX,
                                height: 2.0,
                                color,
                            });
                        }
                        col += if ch == '\t' { 4 } else { 1 };
                    } else {
                        block.get_or_insert(col);
                        col += 1;
                    }
                }
                if let Some(start) = block {
                    quads.push(MinimapQuad {
                        x: 10.0 + start as f32 * MINIMAP_CHAR_PX,
                        y: y + 0.5,
                        width: (col - start) as f32 * MINIMAP_CHAR_PX,
                        height: 2.0,
                        color,
                    });
                }
            }
            if let Some(status) = marker.git {
                let color = match status {
                    GitHunkStatus::Added | GitHunkStatus::Untracked => palette.success,
                    GitHunkStatus::Modified => palette.warning,
                    GitHunkStatus::Deleted => palette.error,
                };
                quads.push(MinimapQuad {
                    x: 2.0,
                    y,
                    width: 2.0,
                    height: MINIMAP_LINE_PX,
                    color,
                });
            }
            if let Some(severity) = marker.diagnostic {
                let color = match severity {
                    labonair_editor::language_services::DiagnosticSeverity::Error => palette.error,
                    labonair_editor::language_services::DiagnosticSeverity::Warning => {
                        palette.warning
                    }
                    labonair_editor::language_services::DiagnosticSeverity::Information
                    | labonair_editor::language_services::DiagnosticSeverity::Hint => palette.info,
                };
                quads.push(MinimapQuad {
                    x: 5.0,
                    y,
                    width: 2.0,
                    height: MINIMAP_LINE_PX,
                    color,
                });
            }
            if marker.cursor {
                quads.push(MinimapQuad {
                    x: 0.0,
                    y,
                    width: 2.0,
                    height: MINIMAP_LINE_PX,
                    color: palette.primary,
                });
            }
        }
        let code = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for quad in &quads {
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(bounds.origin.x + px(quad.x), bounds.origin.y + px(quad.y)),
                            gpui::size(px(quad.width), px(quad.height)),
                        ),
                        quad.color,
                    ));
                }
            },
        )
        .absolute()
        .top(px(8.0))
        .left_0()
        .right_0()
        .h(px(track_length));
        let show_thumb = (self.prefs.minimap_thumb() == EditorMinimapThumb::Always
            || self.minimap_hovered)
            && display.total_rows > display.viewport.height_rows;
        let thumb = show_thumb.then(|| {
            let thumb = div()
                .absolute()
                .top(px(8.0 + layout.thumb_top))
                .left_0()
                .right_0()
                .h(px(layout.thumb_len))
                .bg(palette.muted.opacity(0.18));
            match self.prefs.minimap_thumb_border() {
                EditorMinimapThumbBorder::All => thumb.border_1().border_color(palette.border),
                EditorMinimapThumbBorder::LeftOpen => {
                    thumb.border_l_1().border_color(palette.border)
                }
                EditorMinimapThumbBorder::None => thumb,
            }
        });
        let drag = EditorMinimapDrag {
            total_rows: display.total_rows,
            viewport_rows: display.viewport.height_rows,
        };
        let minimap_total_rows = drag.total_rows;
        let minimap_viewport_rows = drag.viewport_rows;
        let minimap = div()
            .id("editor-minimap")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(minimap_width))
            .overflow_hidden()
            .bg(palette.sidebar.opacity(0.86))
            .border_l_1()
            .border_color(palette.border)
            .child(code)
            .children(thumb)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    let track_start = this
                        .bounds
                        .map_or(8.0, |bounds| f32::from(bounds.origin.y) + 8.0);
                    let row = minimap_scroll_from_pointer(
                        f32::from(event.position.y) - track_start,
                        layout,
                        minimap_total_rows,
                        minimap_viewport_rows,
                    );
                    this.scroll_to_visual_row(row, cx);
                    cx.stop_propagation();
                }),
            )
            .on_drag(drag, |_, _, _, cx| cx.new(|_| EditorDragGhost))
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<EditorMinimapDrag>, _window, cx| {
                    let drag = event.drag(cx);
                    let track_start = f32::from(event.bounds.origin.y) + 8.0;
                    let row = minimap_scroll_from_pointer(
                        f32::from(event.event.position.y) - track_start,
                        layout,
                        drag.total_rows,
                        drag.viewport_rows,
                    );
                    this.scroll_to_visual_row(row, cx);
                },
            ))
            .on_hover({
                let view = cx.entity();
                move |hovered, _window, cx| {
                    view.update(cx, |this, cx| {
                        if this.minimap_hovered != *hovered {
                            this.minimap_hovered = *hovered;
                            cx.notify();
                        }
                    });
                }
            });
        minimap.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_slots_cover_lines_and_reject_invalid_coordinates() {
        assert_eq!(minimap_slot(0, 100, 10), Some(0));
        assert_eq!(minimap_slot(9, 100, 10), Some(0));
        assert_eq!(minimap_slot(10, 100, 10), Some(1));
        assert_eq!(minimap_slot(99, 100, 10), Some(9));
        assert_eq!(minimap_slot(100, 100, 10), None);
        assert_eq!(minimap_slot(0, 0, 10), None);
        assert_eq!(minimap_slot(0, 1, 0), None);

        let mut markers = vec![MinimapLineMarkers::default(); 10];
        mark_minimap_line_range(&mut markers, 100, 15, 35, |marker| {
            marker.search = true;
        });
        assert!(markers[1..=3].iter().all(|marker| marker.search));
        assert!(!markers[0].search);
        assert!(!markers[4].search);
    }

    #[test]
    fn minimap_pointer_scroll_is_centered_and_clamped() {
        let fits = minimap_layout(100, 100, 10, 0.0, 400.0);
        assert_eq!(fits.scroll, 0.0);
        assert_eq!(minimap_scroll_from_pointer(150.0, fits, 100, 10), 45);
        assert_eq!(minimap_scroll_from_pointer(-10.0, fits, 100, 10), 0);
        assert_eq!(minimap_scroll_from_pointer(900.0, fits, 100, 10), 90);
        assert_eq!(minimap_scroll_from_pointer(50.0, fits, 100, 100), 0);

        let top = minimap_layout(1000, 1000, 50, 0.0, 300.0);
        let bottom = minimap_layout(1000, 1000, 50, 950.0, 300.0);
        assert_eq!(top.scroll, 0.0);
        assert_eq!(bottom.scroll, 2700.0);
        assert_eq!(bottom.thumb_top + bottom.thumb_len, 300.0);
    }

    #[test]
    fn minimap_visibility_and_width_follow_display_settings() {
        assert!(!minimap_policy_visible(
            EditorMinimapVisibility::Never,
            EditorMinimapDisplayIn::All,
            true,
            true
        ));
        assert!(!minimap_policy_visible(
            EditorMinimapVisibility::Auto,
            EditorMinimapDisplayIn::All,
            false,
            false
        ));
        assert!(minimap_policy_visible(
            EditorMinimapVisibility::Auto,
            EditorMinimapDisplayIn::All,
            false,
            true
        ));
        assert!(!minimap_policy_visible(
            EditorMinimapVisibility::Always,
            EditorMinimapDisplayIn::ActiveEditor,
            false,
            false
        ));
        assert!(minimap_policy_visible(
            EditorMinimapVisibility::Always,
            EditorMinimapDisplayIn::ActiveEditor,
            true,
            false
        ));
        assert_eq!(minimap_width_pixels(80), 240.0);
        assert_eq!(minimap_width_pixels(0), 76.0);
        assert_eq!(minimap_width_pixels(u32::MAX), 320.0);
    }

    #[test]
    fn minimap_occurrence_slots_collapse_matches_to_visible_marker_rows() {
        let buffer =
            labonair_editor::EditorBuffer::from_text("hit\nhitless\nx\nx\nx\nx\nx\nx\nx\nhit");
        let snapshot = buffer.snapshot();
        assert_eq!(
            find_minimap_occurrence_slots(&snapshot, 10, 10, "hit", false),
            vec![0, 1, 9]
        );
        assert_eq!(
            find_minimap_occurrence_slots(&snapshot, 10, 10, "hit", true),
            vec![0, 9]
        );
    }
}
