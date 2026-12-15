// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Scrollbars, minimap and the occurrence markers they show.

use super::*;

pub(super) const EDITOR_SCROLLBAR_SIZE: f32 = 10.0;
pub(super) const EDITOR_SCROLLBAR_MIN_THUMB: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScrollbarAxis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ScrollbarGeometry {
    pub(super) track_length: f32,
    pub(super) thumb_length: f32,
    pub(super) thumb_offset: f32,
    pub(super) max_scroll: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct EditorScrollbarDrag {
    pub(super) axis: ScrollbarAxis,
    pub(super) geometry: ScrollbarGeometry,
}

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

#[derive(Clone, Debug)]
pub(super) struct SelectionHighlightCache {
    pub(super) revision: Revision,
    pub(super) file_identity: Option<labonair_editor::lifecycle::FileIdentity>,
    pub(super) selected_text: String,
    pub(super) matches: Vec<Match>,
}

pub(super) fn find_selection_highlights(
    snapshot: &BufferSnapshot,
    selected_text: &str,
) -> Vec<Match> {
    if selected_text.is_empty() {
        return Vec::new();
    }
    let query = SearchQuery::new(
        selected_text,
        SearchOptions {
            case_sensitive: true,
            smart_case: false,
            multiline: true,
            ..SearchOptions::default()
        },
    );
    find_all(snapshot, &query)
}

/// Return only the selected columns that belong to `line`. Lines outside the
/// selection must not be painted as full-row selections.
pub(super) fn selection_columns_on_line(
    selection: (Position, Position),
    line: usize,
    line_length: usize,
) -> Option<(usize, usize)> {
    let (start, end) = selection;
    if line < start.line || line > end.line {
        return None;
    }
    let start_column = if line == start.line { start.column } else { 0 };
    let end_column = if line == end.line {
        end.column
    } else {
        line_length
    };
    (end_column > start_column).then_some((start_column, end_column))
}

/// Calculate a compact scrollbar thumb without allowing a zero-sized or
/// out-of-track thumb. The editor uses this for both display rows and columns,
/// so the math remains deterministic and independent of GPUI layout.
pub(super) fn scrollbar_geometry(
    content_extent: usize,
    viewport_extent: usize,
    scroll: usize,
    track_length: f32,
) -> Option<ScrollbarGeometry> {
    scrollbar_geometry_at(content_extent, viewport_extent, scroll as f32, track_length)
}

pub(super) fn scrollbar_geometry_at(
    content_extent: usize,
    viewport_extent: usize,
    scroll: f32,
    track_length: f32,
) -> Option<ScrollbarGeometry> {
    if content_extent <= viewport_extent || track_length <= 0.0 {
        return None;
    }
    let max_scroll = content_extent.saturating_sub(viewport_extent);
    let thumb_length = (track_length * viewport_extent as f32 / content_extent as f32)
        .max(EDITOR_SCROLLBAR_MIN_THUMB)
        .min(track_length);
    let travel = (track_length - thumb_length).max(0.0);
    let scroll = if scroll.is_finite() {
        scroll.clamp(0.0, max_scroll as f32)
    } else {
        0.0
    };
    let thumb_offset = if max_scroll == 0 {
        0.0
    } else {
        travel * scroll / max_scroll as f32
    };
    Some(ScrollbarGeometry {
        track_length,
        thumb_length,
        thumb_offset,
        max_scroll,
    })
}

pub(super) fn scrollbar_scroll_from_pointer(
    pointer: f32,
    track_start: f32,
    geometry: ScrollbarGeometry,
) -> usize {
    let travel = (geometry.track_length - geometry.thumb_length).max(0.0);
    if geometry.max_scroll == 0 || travel <= 0.0 {
        return 0;
    }
    let offset = (pointer - track_start - geometry.thumb_length / 2.0).clamp(0.0, travel);
    (offset / travel * geometry.max_scroll as f32).round() as usize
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

pub(super) fn scrollbar_marker_offset(
    visual_row: usize,
    total_rows: usize,
    track_length: f32,
) -> Option<f32> {
    if total_rows == 0 || track_length <= 0.0 {
        return None;
    }
    let marker_height = 2.0_f32.min(track_length);
    let row = visual_row.min(total_rows - 1);
    Some(
        (row as f32 / total_rows as f32 * track_length)
            .min((track_length - marker_height).max(0.0)),
    )
}

pub(super) fn symbol_at_position(
    snapshot: &labonair_editor::BufferSnapshot,
    position: Position,
) -> Option<String> {
    let line = snapshot.line(position.line);
    let chars = line.chars().collect::<Vec<_>>();
    let is_symbol = |ch: char| ch.is_alphanumeric() || ch == '_';
    let column = if chars.get(position.column).is_some_and(|ch| is_symbol(*ch)) {
        position.column
    } else if position.column > 0
        && chars
            .get(position.column - 1)
            .is_some_and(|ch| is_symbol(*ch))
    {
        position.column - 1
    } else {
        return None;
    };
    let mut start = column;
    let mut end = column + 1;
    while start > 0 && is_symbol(chars[start - 1]) {
        start -= 1;
    }
    while end < chars.len() && is_symbol(chars[end]) {
        end += 1;
    }
    let line_start = snapshot.line_start_byte(position.line);
    let text_start = line_start
        + line
            .char_indices()
            .nth(start)
            .map_or(line.len(), |(byte, _)| byte);
    let text_end = line_start
        + line
            .char_indices()
            .nth(end)
            .map_or(line.len(), |(byte, _)| byte);
    Some(snapshot.text_range(TextRange::new(text_start, text_end)))
}

pub(super) fn find_scrollbar_marker_offsets(
    snapshot: &labonair_editor::BufferSnapshot,
    display: &labonair_editor::DisplaySnapshot,
    track_length: f32,
    text: &str,
    whole_word: bool,
) -> Vec<f32> {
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
    let mut seen_pixels = HashSet::new();
    found
        .matches
        .into_iter()
        .filter_map(|matched| {
            let visual_row = display.logical_line_to_visual_row(matched.start.line);
            let offset = scrollbar_marker_offset(visual_row, display.total_rows, track_length)?;
            seen_pixels
                .insert(offset.round() as usize)
                .then_some(offset)
        })
        .collect()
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

pub(super) fn scrollbar_shows_diagnostic(
    severity: labonair_editor::language_services::DiagnosticSeverity,
    max_severity: EditorDiagnosticMaxSeverity,
) -> bool {
    use labonair_editor::language_services::DiagnosticSeverity as Severity;

    match max_severity {
        EditorDiagnosticMaxSeverity::All => true,
        EditorDiagnosticMaxSeverity::Information => severity != Severity::Hint,
        EditorDiagnosticMaxSeverity::Warning => {
            matches!(severity, Severity::Error | Severity::Warning)
        }
        EditorDiagnosticMaxSeverity::Error => severity == Severity::Error,
    }
}

pub(super) fn scrollbar_policy_visible(
    visibility: EditorScrollbarVisibility,
    overflowing: bool,
) -> bool {
    match visibility {
        EditorScrollbarVisibility::Always => true,
        EditorScrollbarVisibility::Never => false,
        // GPUI does not expose the native scrollbar preference, so `system`
        // currently follows the app's auto-hide behavior.
        EditorScrollbarVisibility::Auto | EditorScrollbarVisibility::System => overflowing,
    }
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

#[derive(Clone)]
pub(super) struct ScrollbarOccurrenceCache {
    pub(super) revision: Revision,
    pub(super) total_rows: usize,
    pub(super) track_height: usize,
    pub(super) selected_text: Option<String>,
    pub(super) symbol: Option<String>,
    pub(super) selected_text_offsets: Vec<f32>,
    pub(super) symbol_offsets: Vec<f32>,
}

impl EditorView {
    pub(super) fn scrollbar_occurrence_offsets(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
        display: &labonair_editor::DisplaySnapshot,
        track_length: f32,
        selected_text: Option<String>,
        symbol: Option<String>,
    ) -> (Vec<f32>, Vec<f32>) {
        let track_height = track_length.round() as usize;
        let cached = self
            .scrollbar_occurrence_cache
            .as_ref()
            .is_some_and(|cache| {
                cache.revision == snapshot.revision()
                    && cache.total_rows == display.total_rows
                    && cache.track_height == track_height
                    && cache.selected_text == selected_text
                    && cache.symbol == symbol
            });
        if !cached {
            let selected_text_offsets = selected_text.as_deref().map_or_else(Vec::new, |text| {
                find_scrollbar_marker_offsets(snapshot, display, track_length, text, false)
            });
            let symbol_offsets = symbol.as_deref().map_or_else(Vec::new, |text| {
                find_scrollbar_marker_offsets(snapshot, display, track_length, text, true)
            });
            self.scrollbar_occurrence_cache = Some(ScrollbarOccurrenceCache {
                revision: snapshot.revision(),
                total_rows: display.total_rows,
                track_height,
                selected_text,
                symbol,
                selected_text_offsets,
                symbol_offsets,
            });
        }
        self.scrollbar_occurrence_cache
            .as_ref()
            .map(|cache| {
                (
                    cache.selected_text_offsets.clone(),
                    cache.symbol_offsets.clone(),
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn selection_highlights(
        &mut self,
        snapshot: &BufferSnapshot,
        selected_text: &str,
    ) -> Vec<Match> {
        let file_identity = self
            .doc
            .file_snapshot()
            .map(|snapshot| snapshot.identity.clone());
        let cached = self
            .selection_highlight_cache
            .as_ref()
            .is_some_and(|cache| {
                cache.revision == snapshot.revision()
                    && cache.file_identity == file_identity
                    && cache.selected_text == selected_text
            });
        if !cached {
            self.selection_highlight_cache = Some(SelectionHighlightCache {
                revision: snapshot.revision(),
                file_identity,
                selected_text: selected_text.to_string(),
                matches: find_selection_highlights(snapshot, selected_text),
            });
        }
        self.selection_highlight_cache
            .as_ref()
            .map(|cache| cache.matches.clone())
            .unwrap_or_default()
    }

    pub(super) fn render_scrollbar_markers(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
        display: &labonair_editor::DisplaySnapshot,
        track_length: f32,
        palette: Palette,
    ) -> Vec<AnyElement> {
        let selection_ranges = self.doc.selection_set().ranges(snapshot);
        let selected_text = self
            .prefs
            .scrollbar_selected_text()
            .then(|| {
                selection_ranges
                    .iter()
                    .find(|range| !range.is_empty())
                    .map(|range| snapshot.text_range(*range))
            })
            .flatten()
            .filter(|text| !text.is_empty() && text.len() <= 256);
        let symbol = self
            .prefs
            .scrollbar_selected_symbol()
            .then(|| symbol_at_position(snapshot, self.doc.cursor))
            .flatten();
        let (selected_text_offsets, symbol_offsets) = self.scrollbar_occurrence_offsets(
            snapshot,
            display,
            track_length,
            selected_text,
            symbol,
        );
        let mut elements = Vec::new();
        let mut seen = HashSet::new();
        for (offsets, color, kind) in [
            (&selected_text_offsets, palette.selected_accent, 2_u8),
            (&symbol_offsets, palette.accent, 3_u8),
        ] {
            for offset in offsets {
                if seen.insert((offset.round() as usize, kind)) {
                    elements.push(
                        div()
                            .absolute()
                            .top(px(*offset))
                            .left_0()
                            .right_0()
                            .h(px(2.0_f32.min(track_length)))
                            .bg(color)
                            .into_any_element(),
                    );
                }
            }
        }
        let mut add_line = |line: usize, color, kind: u8| {
            if line >= snapshot.line_count() {
                return;
            }
            let visual_row = display.logical_line_to_visual_row(line);
            let Some(offset) =
                scrollbar_marker_offset(visual_row, display.total_rows, track_length)
            else {
                return;
            };
            if seen.insert((offset.round() as usize, kind)) {
                elements.push(
                    div()
                        .absolute()
                        .top(px(offset))
                        .left_0()
                        .right_0()
                        .h(px(2.0_f32.min(track_length)))
                        .bg(color)
                        .into_any_element(),
                );
            }
        };

        if self.prefs.scrollbar_cursors() {
            for selection in self.doc.selection_set().selections() {
                add_line(selection.head.resolve(snapshot).line, palette.primary, 0);
            }
        }
        if self.prefs.scrollbar_selected_text() {
            for range in &selection_ranges {
                if range.is_empty() {
                    continue;
                }
                let start = snapshot.byte_to_position(range.start).line;
                let end = snapshot.byte_to_position(range.end).line;
                add_line(start, palette.selected_accent, 1);
                if end != start {
                    add_line(end, palette.selected_accent, 1);
                }
            }
        }
        if self.prefs.scrollbar_search_results() {
            if let Some(search) = &self.find.search {
                for matched in &search.matches {
                    add_line(matched.start.line, palette.info, 4);
                }
            }
        }

        let language_state = self.lsp.state.snapshot();
        if self.diagnostics_enabled()
            && language_state.version == DocumentVersion::from_revision(self.editor_revision())
        {
            for diagnostic in language_state.diagnostics {
                if !scrollbar_shows_diagnostic(
                    diagnostic.severity,
                    self.prefs.scrollbar_diagnostics(),
                ) {
                    continue;
                }
                let color = match diagnostic.severity {
                    labonair_editor::language_services::DiagnosticSeverity::Error => palette.error,
                    labonair_editor::language_services::DiagnosticSeverity::Warning => {
                        palette.warning
                    }
                    labonair_editor::language_services::DiagnosticSeverity::Information
                    | labonair_editor::language_services::DiagnosticSeverity::Hint => palette.info,
                };
                add_line(diagnostic.range.start.line, color, 5);
            }
        }

        if self.prefs.scrollbar_git_diff()
            && self.prefs.git_gutter()
            && self.git_snapshot_is_current(&self.git.gutter)
        {
            for hunk in &self.git.gutter.hunks {
                let color = match hunk.status {
                    GitHunkStatus::Added | GitHunkStatus::Untracked => palette.success,
                    GitHunkStatus::Modified => palette.warning,
                    GitHunkStatus::Deleted => palette.error,
                };
                if hunk.changed_lines.is_empty() {
                    add_line(hunk.new_start.saturating_sub(1) as usize, color, 6);
                } else {
                    for line in &hunk.changed_lines {
                        add_line(*line, color, 6);
                    }
                }
            }
        }
        elements
    }

    pub(super) fn render_scrollbars(
        &mut self,
        display: &labonair_editor::DisplaySnapshot,
        palette: Palette,
        sticky_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (width, height) = self
            .bounds
            .map(|bounds| (f32::from(bounds.size.width), f32::from(bounds.size.height)))
            .unwrap_or((640.0, 480.0));
        let vertical_viewport = if self.prefs.scroll_beyond_last_line() {
            1
        } else {
            display.viewport.height_rows.max(1)
        };
        let visibility = self.prefs.scrollbar_visibility();
        let wrap_enabled = self.wrap_cols() != 0;
        let vertical_overflow = display.total_rows > vertical_viewport;
        let horizontal_overflow =
            !wrap_enabled && display.max_line_width > display.viewport.width_columns.max(1);
        let show_vertical = self.prefs.vertical_scrollbar()
            && scrollbar_policy_visible(visibility, vertical_overflow);
        let show_horizontal = self.prefs.horizontal_scrollbar()
            && !wrap_enabled
            && scrollbar_policy_visible(visibility, horizontal_overflow);
        let vertical_track_length = (height
            - sticky_height
            - if show_horizontal {
                EDITOR_SCROLLBAR_SIZE
            } else {
                0.0
            })
        .max(1.0);
        let horizontal_track_length = (width
            - self.gutter_width
            - if show_vertical {
                EDITOR_SCROLLBAR_SIZE
            } else {
                0.0
            })
        .max(1.0);
        let vertical_scroll = display
            .viewport
            .top_row
            .min(display.total_rows.saturating_sub(vertical_viewport));
        let vertical = scrollbar_geometry_at(
            display.total_rows,
            vertical_viewport,
            vertical_scroll as f32 + self.scroll_offset_y / self.metrics.1.max(1.0),
            vertical_track_length,
        );
        let horizontal = if !wrap_enabled {
            scrollbar_geometry(
                display.max_line_width,
                display.viewport.width_columns.max(1),
                self.scroll_left,
                horizontal_track_length,
            )
        } else {
            None
        };
        let scrollbar_markers = if show_vertical {
            let marker_snapshot = self.doc.snapshot();
            self.render_scrollbar_markers(&marker_snapshot, display, vertical_track_length, palette)
        } else {
            Vec::new()
        };
        let mut vertical_track = div()
            .id("editor-scrollbar-vertical")
            .absolute()
            .top(px(sticky_height))
            .right_0()
            .bottom(px(if show_horizontal {
                EDITOR_SCROLLBAR_SIZE
            } else {
                0.0
            }))
            .w(px(EDITOR_SCROLLBAR_SIZE))
            .bg(palette.muted_bg.opacity(0.25))
            .children(scrollbar_markers);
        if let Some(geometry) = vertical {
            let drag = EditorScrollbarDrag {
                axis: ScrollbarAxis::Vertical,
                geometry,
            };
            let thumb = div()
                .id("editor-scrollbar-vertical-thumb")
                .absolute()
                .top(px(geometry.thumb_offset))
                .left_0()
                .right_0()
                .h(px(geometry.thumb_length))
                .rounded(px(EDITOR_SCROLLBAR_SIZE / 2.0))
                .bg(palette.muted.opacity(0.75))
                .hover(|style| style.bg(palette.accent))
                .tooltip(|window, cx| Tooltip::new("Scroll vertically").build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                    }),
                )
                .on_drag(drag, |_, _, _, cx| cx.new(|_| EditorDragGhost));
            vertical_track = vertical_track.child(thumb);
        }
        let vertical_geometry = vertical;
        vertical_track = vertical_track
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    if let Some(geometry) = vertical_geometry {
                        let start = this
                            .bounds
                            .map(|bounds| f32::from(bounds.origin.y) + sticky_height)
                            .unwrap_or(sticky_height);
                        this.set_scrollbar_position(
                            ScrollbarAxis::Vertical,
                            f32::from(event.position.y),
                            start,
                            geometry,
                            cx,
                        );
                    }
                    cx.stop_propagation();
                }),
            )
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<EditorScrollbarDrag>, _window, cx| {
                    let drag = event.drag(cx);
                    if drag.axis != ScrollbarAxis::Vertical {
                        return;
                    }
                    let start = f32::from(event.bounds.origin.y);
                    this.set_scrollbar_position(
                        ScrollbarAxis::Vertical,
                        f32::from(event.event.position.y),
                        start,
                        drag.geometry,
                        cx,
                    );
                },
            ));

        let mut horizontal_track = div()
            .id("editor-scrollbar-horizontal")
            .absolute()
            .left(px(self.gutter_width))
            .right(px(if show_vertical {
                EDITOR_SCROLLBAR_SIZE
            } else {
                0.0
            }))
            .bottom_0()
            .h(px(EDITOR_SCROLLBAR_SIZE))
            .bg(palette.muted_bg.opacity(0.25));
        if let Some(geometry) = horizontal {
            let drag = EditorScrollbarDrag {
                axis: ScrollbarAxis::Horizontal,
                geometry,
            };
            let thumb = div()
                .id("editor-scrollbar-horizontal-thumb")
                .absolute()
                .left(px(geometry.thumb_offset))
                .top_0()
                .bottom_0()
                .w(px(geometry.thumb_length))
                .rounded(px(EDITOR_SCROLLBAR_SIZE / 2.0))
                .bg(palette.muted.opacity(0.75))
                .hover(|style| style.bg(palette.accent))
                .tooltip(|window, cx| Tooltip::new("Scroll horizontally").build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                    }),
                )
                .on_drag(drag, |_, _, _, cx| cx.new(|_| EditorDragGhost));
            horizontal_track = horizontal_track.child(thumb);
        }
        let horizontal_geometry = horizontal;
        horizontal_track = horizontal_track
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    if let Some(geometry) = horizontal_geometry {
                        let start = this
                            .bounds
                            .map(|bounds| f32::from(bounds.origin.x) + this.gutter_width)
                            .unwrap_or(this.gutter_width);
                        this.set_scrollbar_position(
                            ScrollbarAxis::Horizontal,
                            f32::from(event.position.x),
                            start,
                            geometry,
                            cx,
                        );
                    }
                    cx.stop_propagation();
                }),
            )
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<EditorScrollbarDrag>, _window, cx| {
                    let drag = event.drag(cx);
                    if drag.axis != ScrollbarAxis::Horizontal {
                        return;
                    }
                    let start = f32::from(event.bounds.origin.x);
                    this.set_scrollbar_position(
                        ScrollbarAxis::Horizontal,
                        f32::from(event.event.position.x),
                        start,
                        drag.geometry,
                        cx,
                    );
                },
            ));
        let mut overlay = div().absolute().inset_0();
        if show_vertical {
            overlay = overlay.child(vertical_track);
        }
        if show_horizontal {
            overlay = overlay.child(horizontal_track);
        }
        overlay.into_any_element()
    }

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
    fn scrollbar_thumb_math_clamps_to_track_and_scroll_range() {
        let geometry = scrollbar_geometry(100, 10, usize::MAX, 100.0).expect("overflow");
        assert_eq!(geometry.max_scroll, 90);
        assert_eq!(geometry.thumb_length, EDITOR_SCROLLBAR_MIN_THUMB);
        assert_eq!(geometry.thumb_offset, 76.0);
        assert_eq!(scrollbar_scroll_from_pointer(-20.0, 0.0, geometry), 0);
        assert_eq!(scrollbar_scroll_from_pointer(100.0, 0.0, geometry), 90);
        assert_eq!(scrollbar_scroll_from_pointer(50.0, 0.0, geometry), 45);
        assert!(scrollbar_geometry(10, 10, 0, 100.0).is_none());
    }

    #[test]
    fn scrollbar_visibility_and_diagnostic_severity_follow_settings() {
        use labonair_editor::language_services::DiagnosticSeverity as Severity;

        assert!(scrollbar_policy_visible(
            EditorScrollbarVisibility::Always,
            false
        ));
        assert!(!scrollbar_policy_visible(
            EditorScrollbarVisibility::Never,
            true
        ));
        assert!(!scrollbar_policy_visible(
            EditorScrollbarVisibility::Auto,
            false
        ));
        assert!(scrollbar_policy_visible(
            EditorScrollbarVisibility::System,
            true
        ));

        assert!(scrollbar_shows_diagnostic(
            Severity::Hint,
            EditorDiagnosticMaxSeverity::All
        ));
        assert!(!scrollbar_shows_diagnostic(
            Severity::Hint,
            EditorDiagnosticMaxSeverity::Information
        ));
        assert!(scrollbar_shows_diagnostic(
            Severity::Warning,
            EditorDiagnosticMaxSeverity::Warning
        ));
        assert!(!scrollbar_shows_diagnostic(
            Severity::Information,
            EditorDiagnosticMaxSeverity::Warning
        ));
        assert!(scrollbar_shows_diagnostic(
            Severity::Error,
            EditorDiagnosticMaxSeverity::Error
        ));
        assert!(!scrollbar_shows_diagnostic(
            Severity::Warning,
            EditorDiagnosticMaxSeverity::Error
        ));
    }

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
    fn scrollbar_marker_offsets_follow_visual_rows_and_stay_on_track() {
        assert_eq!(scrollbar_marker_offset(0, 100, 200.0), Some(0.0));
        assert_eq!(scrollbar_marker_offset(99, 100, 200.0), Some(198.0));
        assert_eq!(scrollbar_marker_offset(100, 100, 200.0), Some(198.0));
        assert_eq!(scrollbar_marker_offset(0, 0, 200.0), None);
        assert_eq!(scrollbar_marker_offset(0, 1, 0.0), None);
        assert_eq!(scrollbar_marker_offset(8, 10, 1.0), Some(0.0));
    }

    #[test]
    fn scrollbar_occurrence_markers_use_word_boundaries_and_pixel_density() {
        let buffer =
            labonair_editor::EditorBuffer::from_text("hit\nhitless\nx\nx\nx\nx\nx\nx\nx\nhit");
        let snapshot = buffer.snapshot();
        let display = DisplayMap::build(
            &snapshot,
            Viewport {
                height_rows: 10,
                ..Default::default()
            },
            DisplayConfig::default(),
            &[],
        );
        assert_eq!(
            find_scrollbar_marker_offsets(&snapshot, &display, 5.0, "hit", false),
            vec![0.0, 0.5, 3.0]
        );
        assert_eq!(
            find_scrollbar_marker_offsets(&snapshot, &display, 5.0, "hit", true),
            vec![0.0, 3.0]
        );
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

    #[test]
    fn selected_symbol_lookup_handles_unicode_columns_and_word_edges() {
        let snapshot = labonair_editor::EditorBuffer::from_text("λfoo bar\n ").snapshot();
        assert_eq!(
            symbol_at_position(&snapshot, Position::new(0, 1)).as_deref(),
            Some("λfoo")
        );
        assert_eq!(
            symbol_at_position(&snapshot, Position::new(0, 4)).as_deref(),
            Some("λfoo")
        );
        assert_eq!(symbol_at_position(&snapshot, Position::new(1, 0)), None);
    }

    #[test]
    fn selection_highlights_use_exact_case_and_support_multiline_text() {
        let document = Document::from_file("test.rs".into(), "Foo\nbar\nfoo", 1);
        let snapshot = document.snapshot();

        assert_eq!(
            find_selection_highlights(&snapshot, "Foo\nbar"),
            vec![Match {
                start: Position::new(0, 0),
                end: Position::new(1, 3),
            }]
        );
        assert_eq!(find_selection_highlights(&snapshot, "Foo").len(), 1);
        assert!(find_selection_highlights(&snapshot, "").is_empty());
    }

    #[test]
    fn selection_paint_skips_lines_outside_the_selected_range() {
        let selection = (Position::new(2, 3), Position::new(4, 2));
        assert_eq!(selection_columns_on_line(selection, 1, 8), None);
        assert_eq!(selection_columns_on_line(selection, 2, 8), Some((3, 8)));
        assert_eq!(selection_columns_on_line(selection, 3, 8), Some((0, 8)));
        assert_eq!(selection_columns_on_line(selection, 4, 8), Some((0, 2)));
        assert_eq!(selection_columns_on_line(selection, 5, 8), None);
    }
}
