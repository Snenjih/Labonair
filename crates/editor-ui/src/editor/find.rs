// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Buffer search and replace, and the project search session.

use super::*;

/// Buffer search and project search state.
pub(super) struct FindState {
    pub(super) search: Option<EditorSearch>,
    pub(super) buffer_search_open: bool,
    pub(super) buffer_search_input: Option<Entity<InputState>>,
    pub(super) project_search: ProjectSearchSession,
}

/// Editor-owned query and match state shared by the workspace search overlay
/// and the editor pane header's local buffer-search row. The active match is
/// shown as the editor selection.
#[derive(Default)]
pub(super) struct EditorSearch {
    pub(super) query: SearchQuery,
    pub(super) selection_seed: Option<TextRange>,
    pub(super) matches: Vec<Match>,
    pub(super) active: Option<usize>,
    pub(super) error: Option<SearchError>,
}

pub(super) fn centered_search_scroll_row(
    layout: &DisplaySnapshot,
    position: Position,
    visible_rows: usize,
) -> Option<usize> {
    let (match_row, _) = layout.position_to_display(position)?;
    let visible_rows = visible_rows.max(1);
    let max_top_row = layout.total_rows.saturating_sub(visible_rows);
    Some(match_row.saturating_sub(visible_rows / 2).min(max_top_row))
}

impl EditorSearch {
    pub(super) fn active_match_is(&self, matched: Match) -> bool {
        self.active
            .and_then(|active| self.matches.get(active).copied())
            == Some(matched)
    }
}

impl EditorView {
    /// A one-line pre-fill for the search overlay (current selection).
    pub fn search_seed(&self) -> Option<String> {
        let selection = self
            .doc
            .selected_text()
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        match self.prefs.search_seed_from_cursor() {
            SearchSeedBehavior::Always => selection.or_else(|| {
                let cursor = self.doc.cursor;
                let line = self.doc.snapshot().line(cursor.line);
                word_at_cursor(&line, cursor.column)
            }),
            SearchSeedBehavior::Selection => selection,
            SearchSeedBehavior::Never => None,
        }
    }

    pub(super) fn ensure_buffer_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.buffer_search_input.is_some() {
            return;
        }
        let seed = self.search_seed().unwrap_or_default();
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("Find in buffer…")
                .default_value(seed)
        });
        let editor = cx.entity();
        window
            .subscribe(
                &input,
                cx,
                move |input, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change => {
                        let query = input.read(cx).value().to_string();
                        editor.update(cx, |this, cx| {
                            let _ = this
                                .search_set(SearchQuery::new(query, SearchOptions::default()), cx);
                        });
                    }
                    InputEvent::PressEnter { secondary } => {
                        editor.update(cx, |this, cx| {
                            let _ = this.search_step(!*secondary, cx);
                        });
                    }
                    _ => {}
                },
            )
            .detach();
        self.find.buffer_search_input = Some(input);
    }

    pub(super) fn toggle_buffer_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.buffer_search_open {
            self.find.buffer_search_open = false;
            self.search_close(cx);
            self.focus(window);
        } else {
            self.ensure_buffer_search_input(window, cx);
            self.find.buffer_search_open = true;
            if let Some(input) = self.find.buffer_search_input.clone() {
                let query = input.read(cx).value().to_string();
                let focus_handle = input.read(cx).focus_handle(cx);
                if !query.is_empty() {
                    let _ = self.search_set(SearchQuery::new(query, SearchOptions::default()), cx);
                }
                window.focus(&focus_handle);
            }
        }
        cx.notify();
    }

    /// Start / update the Editor-owned search contract. Workspace only forwards
    /// this typed query from its overlay; it never constructs match state.
    pub fn search_set(
        &mut self,
        query: SearchQuery,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), SearchError> {
        self.find.project_search.cancel();
        let selection_seed = self
            .find
            .search
            .as_ref()
            .and_then(|search| search.selection_seed)
            .or_else(|| self.search_selection_range());
        if query.text.is_empty() {
            self.find.search = None;
            cx.notify();
            return Ok((0, 0));
        }
        let snapshot = self.doc.snapshot();
        let result = match find(&snapshot, &query) {
            Ok(result) => result,
            Err(error) => {
                self.find.search = Some(EditorSearch {
                    query,
                    selection_seed,
                    matches: Vec::new(),
                    active: None,
                    error: Some(error.clone()),
                });
                cx.notify();
                return Err(error);
            }
        };
        let active = next_match_with_wrap(&result.matches, self.doc.cursor, true, query.wrap);
        self.find.search = Some(EditorSearch {
            query,
            selection_seed,
            matches: result.matches,
            active,
            error: None,
        });
        if let Some(active) = active {
            self.select_search_match(active, cx);
        }
        cx.notify();
        Ok(self.search_count())
    }

    /// Step to the next / previous match (wrapping). Returns `(current, total)`.
    pub fn search_step(
        &mut self,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), SearchError> {
        let Some(s) = &self.find.search else {
            return Ok((0, 0));
        };
        if let Some(error) = &s.error {
            return Err(error.clone());
        };
        if s.matches.is_empty() {
            return Ok((0, 0));
        }
        let current = s.active.unwrap_or(0);
        let wrap = s.query.wrap;
        let len = s.matches.len();
        let Some(idx) = (if forward {
            (current + 1 < len)
                .then_some(current + 1)
                .or_else(|| wrap.then_some(0))
        } else {
            (current > 0)
                .then_some(current - 1)
                .or_else(|| wrap.then_some(len - 1))
        }) else {
            return Ok(self.search_count());
        };
        self.select_search_match(idx, cx);
        cx.notify();
        Ok(self.search_count())
    }

    /// Close the search / clear the match state.
    pub fn search_close(&mut self, cx: &mut Context<Self>) {
        self.find.search = None;
        self.find.project_search.cancel();
        cx.notify();
    }

    /// Begin an asynchronous project search. The Editor allocates the
    /// generation and owns the loading state; Workspace only executes the
    /// returned request through its filesystem adapter.
    pub fn begin_project_search(
        &mut self,
        query: ProjectSearchQuery,
        cx: &mut Context<Self>,
    ) -> ProjectSearchRequest {
        self.find.search = None;
        let request = self.find.project_search.begin(query);
        cx.notify();
        request
    }

    pub fn accept_project_search(
        &mut self,
        result: ProjectSearchResult,
        cx: &mut Context<Self>,
    ) -> bool {
        let accepted = self.find.project_search.accept(result);
        if accepted {
            cx.notify();
        }
        accepted
    }

    pub fn fail_project_search(
        &mut self,
        generation: u64,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let accepted = self.find.project_search.fail(generation, message);
        if accepted {
            cx.notify();
        }
        accepted
    }

    pub fn project_buffer_candidate(&self) -> Option<ProjectBufferCandidate> {
        Some(ProjectBufferCandidate {
            path: self.path()?.to_string_lossy().into_owned(),
            snapshot: self.doc.snapshot(),
            can_edit: self.doc.can_edit(),
        })
    }

    pub fn plan_project_replace(
        &self,
        request: &ProjectReplaceRequest,
        buffers: &[ProjectBufferCandidate],
    ) -> Result<ProjectReplacePlan, SearchError> {
        let snapshot = self.find.project_search.snapshot();
        if snapshot.generation != request.generation
            || snapshot.replacement_status != labonair_editor::ProjectReplaceStatus::Applying
        {
            return Err(SearchError {
                message: "project replacement request is stale".to_string(),
            });
        }
        labonair_editor::plan_project_replace(request, &snapshot.hits, buffers)
    }

    pub fn project_search_snapshot(&self) -> ProjectSearchSnapshot {
        self.find.project_search.snapshot()
    }

    pub fn move_project_search_selection(&mut self, delta: isize) -> Option<ProjectSearchHit> {
        self.find.project_search.move_selection(delta)
    }

    /// `(current_1_based, total)` — `0` current means no match / no search.
    pub fn search_count(&self) -> (usize, usize) {
        match &self.find.search {
            Some(s) if !s.matches.is_empty() => {
                (s.active.map_or(0, |active| active + 1), s.matches.len())
            }
            Some(s) => (0, s.matches.len()),
            None => (0, 0),
        }
    }

    /// Current byte range used by selection-scoped buffer search.
    pub fn search_selection_scope(&self) -> Option<TextRange> {
        self.find
            .search
            .as_ref()
            .and_then(|search| search.query.selection_range)
    }

    pub fn search_error(&self) -> Option<&str> {
        self.find
            .search
            .as_ref()
            .and_then(|search| search.error.as_ref())
            .map(|error| error.message.as_str())
    }

    pub fn search_can_replace(&self) -> bool {
        self.doc.can_edit()
            && self
                .find
                .search
                .as_ref()
                .is_some_and(|search| search.error.is_none() && !search.matches.is_empty())
    }

    /// Replace the active Editor match through the canonical Document
    /// transaction. The Workspace overlay cannot mutate the document itself.
    pub fn search_replace_one(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<bool, SearchError> {
        let Some(search) = &self.find.search else {
            return Ok(false);
        };
        let Some(active) = search.active else {
            return Ok(false);
        };
        let query = search.query.clone();
        let snapshot = self.doc.snapshot();
        let edits = replace_one(&snapshot, &query, replacement, active)?
            .into_iter()
            .collect::<Vec<_>>();
        if edits.is_empty() {
            return Ok(false);
        }
        let replaced = self.doc.replace_one(&query, replacement, active)?;
        if replaced {
            if let Some(search) = &mut self.find.search {
                search.query.map_selection_range_through_edits(&edits);
                search.selection_seed = search
                    .selection_seed
                    .map(|range| map_range_through_edits(range, &edits));
            }
            self.refresh_matches();
            if let Some(active) = self.find.search.as_ref().and_then(|search| search.active) {
                self.select_search_match(active, cx);
            }
            cx.notify();
        }
        Ok(replaced)
    }

    /// Replace all Editor matches in one canonical undoable transaction.
    pub fn search_replace_all(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<usize, SearchError> {
        let Some(search) = &self.find.search else {
            return Ok(0);
        };
        let query = search.query.clone();
        let snapshot = self.doc.snapshot();
        let edits = replace_all_checked(&snapshot, &query, replacement)?;
        if edits.is_empty() {
            return Ok(0);
        }
        let count = self.doc.replace_all_checked(&query, replacement)?;
        if count > 0 {
            if let Some(search) = &mut self.find.search {
                search.query.map_selection_range_through_edits(&edits);
                search.selection_seed = search
                    .selection_seed
                    .map(|range| map_range_through_edits(range, &edits));
            }
            self.refresh_matches();
            if let Some(active) = self.find.search.as_ref().and_then(|search| search.active) {
                self.select_search_match(active, cx);
            }
            cx.notify();
        }
        Ok(count)
    }

    /// Re-run the active search's matcher after a buffer edit, keeping the
    /// active index in range. No-op when no search is active.
    pub(super) fn refresh_matches(&mut self) {
        if let Some(s) = &mut self.find.search {
            let snapshot = self.doc.snapshot();
            match find(&snapshot, &s.query) {
                Ok(result) => {
                    s.matches = result.matches;
                    s.active = if s.matches.is_empty() {
                        None
                    } else {
                        Some(s.active.unwrap_or(0).min(s.matches.len() - 1))
                    };
                    s.error = None;
                }
                Err(error) => {
                    s.matches.clear();
                    s.active = None;
                    s.error = Some(error);
                }
            }
        }
    }

    pub(super) fn select_search_match(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(s) = &mut self.find.search else {
            return;
        };
        let Some(m) = s.matches.get(idx).copied() else {
            return;
        };
        s.active = Some(idx);
        self.doc.set_caret(m.start, false);
        self.doc.set_caret(m.end, true);
        if self.prefs.search_center_on_match() {
            let scroll_line = {
                let snapshot = self.doc.snapshot();
                let config = self.display_config();
                let visible_rows = self.visible_rows();
                let layout = self.display_layout(&snapshot, config);
                centered_search_scroll_row(layout, m.start, visible_rows)
            };
            if let Some(scroll_row) = scroll_line {
                self.scroll_to_visual_row(scroll_row, cx);
            } else {
                self.ensure_cursor_visible(cx);
            }
        } else {
            self.ensure_cursor_visible(cx);
        }
    }

    pub(super) fn render_buffer_search_bar(
        &self,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let input = self.find.buffer_search_input.as_ref()?;
        let field_state = if input.read(cx).focus_handle(cx).is_focused(window) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        let (current, total) = self.search_count();
        let count_text = if let Some(error) = self.search_error() {
            SharedString::from(error.to_string())
        } else {
            SharedString::from(format!("{current}/{total}"))
        };
        let count_color = if self.search_error().is_some() {
            palette.error
        } else {
            palette.muted
        };
        let previous = icon_button_builder(
            "editor-buffer-search-previous",
            palette,
            IconName::ChevronUp,
        )
        .size(ButtonSize::IconSm)
        .shape(IconButtonShape::Square)
        .tooltip("Previous Match")
        .render()
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            let _ = this.search_step(false, cx);
        }));
        let next = icon_button_builder("editor-buffer-search-next", palette, IconName::ChevronDown)
            .size(ButtonSize::IconSm)
            .shape(IconButtonShape::Square)
            .tooltip("Next Match")
            .render()
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                let _ = this.search_step(true, cx);
            }));
        let close = icon_button_builder("editor-buffer-search-close", palette, IconName::Close)
            .size(ButtonSize::IconSm)
            .shape(IconButtonShape::Square)
            .tooltip("Close Search")
            .render()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_buffer_search(window, cx);
            }));
        Some(
            div()
                .id("editor-buffer-search")
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .h(px(36.0))
                .px_2()
                .flex_shrink_0()
                .bg(palette.bg)
                .border_b_1()
                .border_color(palette.border)
                .child(div().flex_1().min_w_0().child(text_field_surface(
                    "editor-buffer-search-input",
                    palette,
                    field_state,
                    text_input(input, palette),
                )))
                .child(
                    div()
                        .min_w(px(64.0))
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(count_color)
                        .child(count_text),
                )
                .child(previous)
                .child(next)
                .child(close)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;
    use labonair_editor::SearchOptions;

    #[gpui::test]
    fn find_navigates_matches(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("t.txt".into(), "x y x y x", 1);
                let (cur, total) = v
                    .search_set(SearchQuery::new("x", Default::default()), cx)
                    .unwrap();
                assert_eq!(total, 3);
                assert!(cur >= 1);
                let (cur2, _) = v.search_step(true, cx).unwrap();
                assert_ne!(cur, cur2);
                assert!(v.doc.selection().is_some());
            });
        });
    }

    #[gpui::test]
    fn center_on_match_preference_centers_the_active_buffer_search_result(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| editor.search_center_on_match = Some(true));
        });
        cx.update(|cx| {
            view.update(cx, |editor, cx| {
                let text = (0..40)
                    .map(|line| if line == 20 { "target" } else { "line" })
                    .collect::<Vec<_>>()
                    .join("\n");
                editor.doc = Document::from_file("many.rs".into(), &text, 1);
                editor.metrics = (10.0, 18.0);
                editor.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(500.0),
                        height: px(180.0),
                    },
                });
                editor.apply_prefs(cx);
                assert_eq!(
                    editor
                        .search_set(SearchQuery::new("target", SearchOptions::default()), cx)
                        .unwrap(),
                    (1, 1)
                );
                assert_eq!(editor.scroll_top, 15);
            });
        });
    }

    #[gpui::test]
    fn search_replace_actions_use_typed_state_and_one_undo_step(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("t.txt".into(), "one two\none three", 1);
                let query = SearchQuery::new(
                    "(one) (\\w+)",
                    SearchOptions {
                        regex: true,
                        multiline: true,
                        ..Default::default()
                    },
                );
                assert_eq!(v.search_set(query, cx).unwrap(), (1, 2));
                assert!(v.search_replace_one("$2-$1", cx).unwrap());
                assert_eq!(v.doc.text(), "two-one\none three");
                assert_eq!(v.search_replace_all("$2/$1", cx).unwrap(), 1);
                assert_eq!(v.doc.text(), "two-one\nthree/one");
                v.doc.undo();
                assert_eq!(v.doc.text(), "two-one\none three");
            });
        });
    }

    #[gpui::test]
    fn invalid_editor_regex_is_an_inline_error_and_disables_actions(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("t.txt".into(), "text", 1);
                let query = SearchQuery::new(
                    "[",
                    SearchOptions {
                        regex: true,
                        ..Default::default()
                    },
                );
                assert!(v.search_set(query, cx).is_err());
                assert!(v.search_error().is_some());
                assert_eq!(v.search_count(), (0, 0));
                assert!(!v.search_can_replace());
            });
        });
    }

    #[test]
    fn centered_search_scroll_row_centers_matches_and_clamps_at_document_edges() {
        let text = (0..40)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let snapshot = labonair_editor::EditorBuffer::from_text(&text).snapshot();
        let layout = DisplayMap::build(
            &snapshot,
            Viewport {
                height_rows: snapshot.byte_len() + 1,
                ..Default::default()
            },
            DisplayConfig::default(),
            &[],
        );

        assert_eq!(
            centered_search_scroll_row(&layout, Position::new(20, 0), 10),
            Some(15)
        );
        assert_eq!(
            centered_search_scroll_row(&layout, Position::new(2, 0), 10),
            Some(0)
        );
        assert_eq!(
            centered_search_scroll_row(&layout, Position::new(39, 0), 10),
            Some(30)
        );
    }
}
