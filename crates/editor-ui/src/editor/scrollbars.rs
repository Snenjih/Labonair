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
    if position.column > line.chars().count() {
        return None;
    }
    labonair_editor::word_at_cursor(&line, position.column)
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
        assert_eq!(symbol_at_position(&snapshot, Position::new(0, 9)), None);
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
