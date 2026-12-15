// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Keyboard, modal editing and pointer selection.

use super::*;

/// A pointer gesture keeps its original selection state so a drag is one
/// selection-history step regardless of how many mouse-move events it emits.
#[derive(Clone, Debug)]
pub(super) struct EditorSelectionDrag {
    pub(super) previous: SelectionSet,
    pub(super) preserved: Vec<Selection>,
    pub(super) anchor: Anchor,
    pub(super) columnar: bool,
    pub(super) origin_visual_row: usize,
    pub(super) origin_display_column: usize,
}

/// A press that starts inside a single selection stays pending until the
/// pointer moves. A plain click still places the caret; moving and releasing
/// instead moves the selected text in one editor transaction.
#[derive(Clone, Debug)]
pub(super) struct EditorTextDrag {
    pub(super) origin: Point<Pixels>,
    pub(super) click_position: Position,
    pub(super) moved: bool,
}

/// The divider's cursor communicates the resize operation; the drag payload
/// itself intentionally renders no visual content.
pub(super) struct EditorDragGhost;

impl Render for EditorDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A GPUI keystroke that produces a single printable character, if any.
pub(super) fn printable(ks: &gpui::Keystroke) -> Option<String> {
    let text = ks.key_char.clone()?;
    if text.chars().any(|c| c.is_control()) || text.is_empty() {
        return None;
    }
    Some(text)
}

pub(super) fn should_auto_pair_bracket(
    character: char,
    has_nonempty_selection: bool,
    auto_close: bool,
    auto_surround: bool,
) -> bool {
    if matches!(character, '(' | '[' | '{' | '\'' | '"') && has_nonempty_selection {
        auto_surround
    } else if matches!(character, '(' | '[' | '{' | ')' | ']' | '}' | '\'' | '"') {
        auto_close
    } else {
        false
    }
}

pub(super) fn multi_cursor_modifier_active(
    modifier: MultiCursorModifier,
    alt: bool,
    control: bool,
    platform: bool,
) -> bool {
    match modifier {
        MultiCursorModifier::Alt => alt,
        MultiCursorModifier::Control => control,
        MultiCursorModifier::Platform => platform,
    }
}

impl EditorView {
    pub(super) fn insert_printable(&mut self, text: &str, cx: &mut Context<Self>) {
        let mut characters = text.chars();
        let Some(character) = characters.next() else {
            return;
        };
        let single_character = characters.next().is_none();
        if single_character
            && character == '>'
            && matches!(self.doc.language, Language::Html | Language::Xml)
        {
            self.execute_command(EditorCommand::Edit(EditIntent::TypeTagClose), cx);
        } else if single_character
            && should_auto_pair_bracket(
                character,
                self.doc
                    .selection_set()
                    .ranges(&self.doc.snapshot())
                    .iter()
                    .any(|range| !range.is_empty()),
                self.prefs.auto_close_brackets(),
                self.prefs.auto_surround(),
            )
        {
            self.execute_command(EditorCommand::Edit(EditIntent::TypeBracket(character)), cx);
        } else {
            self.execute_command(EditorCommand::Edit(EditIntent::Insert(text.to_owned())), cx);
        }
    }

    pub(super) fn insert_newline(&mut self, cx: &mut Context<Self>) {
        let indent = self.indent_unit();
        self.execute_command(
            EditorCommand::Edit(EditIntent::AutoIndent { unit: indent }),
            cx,
        );
    }

    pub(super) fn on_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_active() {
            return;
        }
        let ks = &ev.keystroke;
        let m = &ks.modifiers;

        if self
            .emmet_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            if ks.key.as_str() == "escape" && !m.platform && !m.control && !m.alt {
                self.cancel_emmet(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if self.emmet_requested
            && ks.key.as_str() == "escape"
            && !m.platform
            && !m.control
            && !m.alt
        {
            self.cancel_emmet(window, cx);
            cx.stop_propagation();
            return;
        }

        if self.go_to_line_requested
            && ks.key.as_str() == "escape"
            && !m.platform
            && !m.control
            && !m.alt
        {
            self.cancel_go_to_line_column(cx);
            cx.stop_propagation();
            return;
        }

        if self.lsp.workspace_symbol_requested
            && ks.key.as_str() == "escape"
            && !m.platform
            && !m.control
            && !m.alt
        {
            self.cancel_workspace_symbol_query(cx);
            cx.stop_propagation();
            return;
        }

        if self.lsp.workspace_symbols_request_serial.is_some()
            && ks.key.as_str() == "escape"
            && !m.platform
            && !m.control
            && !m.alt
        {
            self.lsp.workspace_symbols_request_serial = None;
            self.lsp.navigation_results = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }

        if self.lsp.call_hierarchy_open
            && ks.key.as_str() == "escape"
            && !m.platform
            && !m.control
            && !m.alt
        {
            self.lsp.call_hierarchy_open = false;
            cx.notify();
            cx.stop_propagation();
            return;
        }

        if self.lsp.navigation_results.is_some() {
            let handled = match ks.key.as_str() {
                "escape" if !m.platform && !m.control && !m.alt => {
                    self.lsp.navigation_results = None;
                    self.lsp.project_diagnostics = None;
                    cx.notify();
                    true
                }
                "up" if !m.platform && !m.control && !m.alt => {
                    self.move_navigation_result_selection(-1, cx);
                    true
                }
                "down" if !m.platform && !m.control && !m.alt => {
                    self.move_navigation_result_selection(1, cx);
                    true
                }
                "enter" if !m.platform && !m.control && !m.alt => {
                    self.select_navigation_result(self.lsp.navigation_results_selected, window, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }

        if self.lsp.completion_visible {
            let handled = match ks.key.as_str() {
                "escape" if !m.platform && !m.control && !m.alt => {
                    self.dismiss_completion();
                    cx.notify();
                    true
                }
                "up" if !m.platform && !m.control && !m.alt => {
                    self.move_completion_selection(-1, cx);
                    true
                }
                "down" if !m.platform && !m.control && !m.alt => {
                    self.move_completion_selection(1, cx);
                    true
                }
                "p" if m.control && !m.platform && !m.alt => {
                    self.move_completion_selection(-1, cx);
                    true
                }
                "n" if m.control && !m.platform && !m.alt => {
                    self.move_completion_selection(1, cx);
                    true
                }
                "tab" | "enter" if !m.platform && !m.control && !m.alt => {
                    self.apply_completion_item(self.lsp.completion_selected, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }

        if m.platform && !m.control && !m.alt {
            match ks.key.as_str() {
                "s" => self.save(cx),
                "z" if m.shift => self.edit(cx, Document::redo),
                "z" => self.edit(cx, Document::undo),
                "y" => self.edit(cx, Document::redo),
                "a" => {
                    self.doc.select_all();
                    cx.notify();
                }
                "c" => self.copy(cx),
                "x" => self.cut(cx),
                "v" => self.paste(cx),
                "left" => self.navigate(Motion::LineStart, m.shift, cx),
                "right" => self.navigate(Motion::LineEnd, m.shift, cx),
                "up" => self.navigate(Motion::DocStart, m.shift, cx),
                "down" => self.navigate(Motion::DocEnd, m.shift, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }

        if m.alt && !m.platform && !m.control {
            match ks.key.as_str() {
                "left" => self.navigate(Motion::WordLeft, m.shift, cx),
                "right" => self.navigate(Motion::WordRight, m.shift, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }

        // Vim mode: consume the keystroke in the modal state machine.
        // Insert mode lets non-text keys (arrows, page-up/down) fall through to
        // the regular editor navigation below.
        if self.vim.is_some() {
            if let Some(key) = self.vim_key(ks) {
                self.handle_vim(key, cx);
                cx.stop_propagation();
                return;
            }
        }

        if self.helix.is_some() {
            if let Some(key) = self.helix_key(ks) {
                if self.handle_helix(key, cx) {
                    cx.stop_propagation();
                    return;
                }
            }
        }

        if m.control || m.alt {
            return;
        }

        let rows = self.visible_rows().saturating_sub(1).max(1);
        match ks.key.as_str() {
            "left" => self.navigate(Motion::Left, m.shift, cx),
            "right" => self.navigate(Motion::Right, m.shift, cx),
            "up" => {
                if self.doc.selection_set().len() > 1 || !self.wrap_vertical(false, m.shift, cx) {
                    self.navigate(Motion::Up, m.shift, cx)
                }
            }
            "down" => {
                if self.doc.selection_set().len() > 1 || !self.wrap_vertical(true, m.shift, cx) {
                    self.navigate(Motion::Down, m.shift, cx)
                }
            }
            "home" => {
                if self.doc.selection_set().len() > 1 || !self.wrap_horizontal(false, m.shift, cx) {
                    self.navigate(Motion::LineStart, m.shift, cx)
                }
            }
            "end" => {
                if self.doc.selection_set().len() > 1 || !self.wrap_horizontal(true, m.shift, cx) {
                    self.navigate(Motion::LineEnd, m.shift, cx)
                }
            }
            "pageup" => self.navigate(Motion::PageUp(rows), m.shift, cx),
            "pagedown" => self.navigate(Motion::PageDown(rows), m.shift, cx),
            "enter" => self.insert_newline(cx),
            "tab" if m.shift => {
                let indent = self.indent_unit();
                self.execute_command(
                    EditorCommand::Edit(EditIntent::Outdent { unit: indent }),
                    cx,
                );
            }
            "tab" => {
                let indent = self.indent_unit();
                self.execute_command(EditorCommand::Edit(EditIntent::Insert(indent)), cx);
            }
            "backspace" => {
                self.handle_backspace(cx);
            }
            "delete" => {
                self.execute_command(EditorCommand::Edit(EditIntent::DeleteForward), cx);
            }
            "escape" => {}
            _ => {
                if let Some(text) = printable(ks) {
                    self.insert_printable(&text, cx);
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }

    /// Translate a keystroke into a [`VimKey`], or `None` to let the regular
    /// editor navigation handle it (arrow / paging keys in insert mode).
    pub(super) fn vim_key(&self, ks: &gpui::Keystroke) -> Option<VimKey> {
        let m = &ks.modifiers;
        let insert = matches!(
            self.vim.as_ref().map(Vim::mode),
            Some(VimMode::Insert | VimMode::Replace)
        );
        match ks.key.as_str() {
            "escape" => Some(VimKey::Esc),
            "enter" | "return" => Some(VimKey::Enter),
            "backspace" => Some(VimKey::Backspace),
            "tab" => Some(VimKey::Tab),
            "r" if m.control => Some(VimKey::Redo),
            "left" if !insert => Some(VimKey::Char('h')),
            "right" if !insert => Some(VimKey::Char('l')),
            "up" if !insert => Some(VimKey::Char('k')),
            "down" if !insert => Some(VimKey::Char('j')),
            _ => {
                if m.control || m.platform || m.alt {
                    None
                } else {
                    printable(ks)
                        .and_then(|s| s.chars().next())
                        .map(VimKey::Char)
                }
            }
        }
    }

    pub(super) fn handle_vim(&mut self, key: VimKey, cx: &mut Context<Self>) {
        if key == VimKey::Backspace
            && self.vim.as_ref().map(Vim::mode) == Some(VimMode::Insert)
            && self.prefs.auto_close_brackets()
        {
            self.handle_backspace(cx);
            return;
        }

        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let Some(vim) = self.vim.as_mut() else {
            return;
        };
        let resp = vim.on_key(&mut self.doc, key);
        if resp.handled {
            self.ensure_cursor_visible(cx);
            self.refresh_matches();
            cx.emit(EditorEvent::Changed);
            if !dirty_before && self.doc.is_dirty() {
                cx.emit(EditorEvent::Edited);
            }
            if self.editor_revision() != revision_before {
                self.emit_buffer_changed(cx);
                self.sync_language_service_document(cx);
                self.refresh_git(cx);
            }
            self.schedule_autosave(cx);
            cx.notify();
        }
        if resp.save {
            self.save(cx);
        }
        if resp.reload {
            self.reload_from_disk(cx);
        }
        if resp.quit {
            cx.emit(EditorEvent::CloseRequested);
        }
    }

    pub(super) fn handle_backspace(&mut self, cx: &mut Context<Self>) {
        let intent = if self.prefs.auto_close_brackets() {
            EditIntent::DeleteBracketPairBackward
        } else {
            EditIntent::DeleteBackward
        };
        self.execute_command(EditorCommand::Edit(intent), cx);
    }

    pub(super) fn helix_key(&self, ks: &gpui::Keystroke) -> Option<HelixKey> {
        let helix = self.helix.as_ref()?;
        let modifiers = &ks.modifiers;
        let insert = helix.mode() == HelixMode::Insert;
        if modifiers.control && !modifiers.platform && !modifiers.alt && ks.key == "r" {
            return Some(HelixKey::Redo);
        }
        if modifiers.control || modifiers.platform || modifiers.alt {
            return None;
        }
        match ks.key.as_str() {
            "escape" => Some(HelixKey::Escape),
            "enter" | "return" if !insert => Some(HelixKey::Enter),
            "backspace" if !insert => Some(HelixKey::Backspace),
            "delete" if !insert => Some(HelixKey::Delete),
            "tab" if !insert => Some(HelixKey::Tab),
            "left" if !insert => Some(HelixKey::Char('h')),
            "right" if !insert => Some(HelixKey::Char('l')),
            "up" if !insert => Some(HelixKey::Char('k')),
            "down" if !insert => Some(HelixKey::Char('j')),
            _ if !insert => printable(ks)
                .and_then(|text| text.chars().next())
                .map(HelixKey::Char),
            _ => None,
        }
    }

    pub(super) fn handle_helix(&mut self, key: HelixKey, cx: &mut Context<Self>) -> bool {
        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        let handled = self
            .helix
            .as_mut()
            .is_some_and(|helix| helix.on_key(&mut self.doc, key));
        if !handled {
            return false;
        }

        self.ensure_cursor_visible(cx);
        self.refresh_matches();
        cx.emit(EditorEvent::Changed);
        if !dirty_before && self.doc.is_dirty() {
            cx.emit(EditorEvent::Edited);
        }
        if self.editor_revision() != revision_before {
            self.emit_buffer_changed(cx);
            self.sync_language_service_document(cx);
            self.refresh_git(cx);
        }
        self.schedule_autosave(cx);
        cx.notify();
        true
    }

    pub(super) fn display_coordinates_at(&mut self, p: Point<Pixels>) -> Option<(usize, usize)> {
        let origin = self.bounds.map(|b| b.origin).unwrap_or_default();
        let (cw, lh) = self.metrics;
        if cw <= 0.0 || lh <= 0.0 {
            return None;
        }
        let x = (f32::from(p.x - origin.x) - self.gutter_width).max(0.0);
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        self.display_layout(&snapshot, config);
        let scroll_top = self.scroll_top;
        let scroll_left = self.scroll_left;
        let scroll_visual_top = self.scroll_visual_top;
        let y = (f32::from(p.y - origin.y) + self.scroll_offset_y).max(0.0);
        let layout = self.display_layout(&snapshot, config);
        let first_row =
            scroll_visual_top.unwrap_or_else(|| layout.logical_line_to_visual_row(scroll_top));
        let visual_row = first_row.saturating_add((y / lh) as usize);
        let display_column = ((x / cw) + 0.5) as usize + scroll_left;
        Some((visual_row, display_column))
    }

    pub(super) fn position_at(&mut self, p: Point<Pixels>) -> Position {
        let snapshot = self.doc.snapshot();
        let config = self.display_config();
        let Some((visual_row, display_column)) = self.display_coordinates_at(p) else {
            return self.doc.cursor;
        };
        let layout = self.display_layout(&snapshot, config);
        layout
            .display_to_position(visual_row, display_column)
            .unwrap_or_else(|| Position::new(snapshot.line_count().saturating_sub(1), 0))
    }

    pub(super) fn begin_selection_drag(
        &mut self,
        point: Point<Pixels>,
        shift: bool,
        multi_cursor: bool,
    ) {
        let previous = self.doc.selection_set();
        let snapshot = self.doc.snapshot();
        let coordinates = self.display_coordinates_at(point).unwrap_or((0, 0));
        let position = self.position_at(point);
        let head = Anchor::new(snapshot.position_to_byte(position), AnchorAffinity::After);

        let (preserved, anchor) = if shift && !multi_cursor {
            let primary_index = previous.primary_index();
            let anchor = previous.primary().anchor;
            let preserved = previous
                .selections()
                .iter()
                .enumerate()
                .filter_map(|(index, selection)| (index != primary_index).then_some(*selection))
                .collect();
            (preserved, anchor)
        } else if multi_cursor {
            (
                previous.selections().to_vec(),
                Anchor::new(head.offset(), AnchorAffinity::Before),
            )
        } else {
            (
                Vec::new(),
                Anchor::new(head.offset(), AnchorAffinity::Before),
            )
        };

        let mut selections = preserved.clone();
        selections.push(Selection { anchor, head });
        let selection_set = SelectionSet::from_selections(selections, preserved.len());
        self.doc.set_selection_set_transient(selection_set);
        self.selection_drag = Some(EditorSelectionDrag {
            previous,
            preserved,
            anchor,
            columnar: multi_cursor,
            origin_visual_row: coordinates.0,
            origin_display_column: coordinates.1,
        });
    }

    pub(super) fn begin_text_drag(
        &mut self,
        point: Point<Pixels>,
        shift: bool,
        multi_cursor: bool,
    ) -> bool {
        self.text_drag = None;
        if shift || multi_cursor || !self.prefs.drag_and_drop_selection() {
            return false;
        }

        let selections = self.doc.selection_set();
        if selections.len() != 1 {
            return false;
        }
        let snapshot = self.doc.snapshot();
        let range = selections.primary().range().resolve(&snapshot);
        if range.is_empty() {
            return false;
        }

        let click_position = self.position_at(point);
        let offset = snapshot.position_to_byte(click_position);
        if !(range.start..range.end).contains(&offset) {
            return false;
        }

        self.text_drag = Some(EditorTextDrag {
            origin: point,
            click_position,
            moved: false,
        });
        true
    }

    pub(super) fn update_text_drag(&mut self, point: Point<Pixels>) {
        if let Some(drag) = self.text_drag.as_mut() {
            let delta_x = f32::from(point.x - drag.origin.x).abs();
            let delta_y = f32::from(point.y - drag.origin.y).abs();
            drag.moved |= delta_x >= 3.0 || delta_y >= 3.0;
        }
    }

    pub(super) fn finish_text_drag(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.text_drag.take() else {
            return;
        };

        if drag.moved {
            let destination = self.position_at(point);
            let offset = self.doc.snapshot().position_to_byte(destination);
            let _ = self.execute_command(
                EditorCommand::Edit(EditIntent::MoveSelectionTo { offset }),
                cx,
            );
        } else {
            self.doc.set_caret(drag.click_position, false);
            cx.notify();
        }
    }

    pub(super) fn update_selection_drag(&mut self, point: Point<Pixels>) {
        let Some(drag) = self.selection_drag.clone() else {
            return;
        };
        let snapshot = self.doc.snapshot();
        if drag.columnar {
            let (current_visual_row, current_display_column) = self
                .display_coordinates_at(point)
                .unwrap_or((drag.origin_visual_row, drag.origin_display_column));
            let config = self.display_config();
            let (columnar_selections, columnar_primary) = {
                let layout = self.display_layout(&snapshot, config);
                let last_row = layout.total_rows.saturating_sub(1);
                let origin_row = drag.origin_visual_row.min(last_row);
                let current_row = current_visual_row.min(last_row);
                let start_row = origin_row.min(current_row);
                let end_row = origin_row.max(current_row);
                let mut selections = Vec::new();
                let mut primary = 0;
                for visual_row in start_row..=end_row {
                    let (Some(anchor_position), Some(head_position)) = (
                        layout.display_to_position(visual_row, drag.origin_display_column),
                        layout.display_to_position(visual_row, current_display_column),
                    ) else {
                        continue;
                    };
                    if visual_row == current_row {
                        primary = selections.len();
                    }
                    selections.push(Selection {
                        anchor: Anchor::new(
                            snapshot.position_to_byte(anchor_position),
                            AnchorAffinity::Before,
                        ),
                        head: Anchor::new(
                            snapshot.position_to_byte(head_position),
                            AnchorAffinity::After,
                        ),
                    });
                }
                (selections, primary)
            };
            let mut selections = drag.preserved;
            let primary = selections.len() + columnar_primary;
            selections.extend(columnar_selections);
            let selection_set = SelectionSet::from_selections(selections, primary);
            self.doc.set_selection_set_transient(selection_set);
            return;
        }
        let position = self.position_at(point);
        let head = Anchor::new(snapshot.position_to_byte(position), AnchorAffinity::After);
        let mut selections = drag.preserved;
        let primary = selections.len();
        selections.push(Selection {
            anchor: drag.anchor,
            head,
        });
        self.doc
            .set_selection_set_transient(SelectionSet::from_selections(selections, primary));
    }

    pub(super) fn finish_selection_drag(&mut self) {
        if let Some(drag) = self.selection_drag.take() {
            self.doc.commit_selection_change(drag.previous);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[test]
    fn auto_close_and_auto_surround_settings_gate_bracket_input_independently() {
        assert!(should_auto_pair_bracket('(', false, true, false));
        assert!(!should_auto_pair_bracket('(', false, false, true));
        assert!(should_auto_pair_bracket('(', true, false, true));
        assert!(!should_auto_pair_bracket('(', true, true, false));
        assert!(should_auto_pair_bracket(')', false, true, false));
        assert!(!should_auto_pair_bracket(')', false, false, true));
        assert!(!should_auto_pair_bracket('x', true, true, true));
    }

    #[test]
    fn multi_cursor_modifier_matches_only_its_configured_input() {
        assert!(multi_cursor_modifier_active(
            MultiCursorModifier::Alt,
            true,
            false,
            false
        ));
        assert!(!multi_cursor_modifier_active(
            MultiCursorModifier::Alt,
            false,
            true,
            true
        ));
        assert!(multi_cursor_modifier_active(
            MultiCursorModifier::Control,
            false,
            true,
            false
        ));
        assert!(multi_cursor_modifier_active(
            MultiCursorModifier::Platform,
            false,
            false,
            true
        ));
    }

    #[gpui::test]
    fn html_greater_than_input_routes_through_editor_tag_completion(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("index.html".into(), "<section", 1);
                this.doc.set_caret(Position::new(0, 8), false);

                this.insert_printable(">", cx);

                assert_eq!(this.doc.text(), "<section></section>");
                assert_eq!(this.doc.cursor, Position::new(0, 9));
            });
        });
    }

    #[gpui::test]
    fn alt_pointer_drag_adds_rectangular_selections_and_undoes_as_one_step(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(120.0),
                        height: px(80.0),
                    },
                });
                this.doc =
                    Document::from_file("test.txt".into(), "abcdef\nuvwxyz\n012345\nlast", 1);
                this.doc.cursor = Position::new(3, 1);

                this.begin_selection_drag(gpui::point(px(30.0), px(0.0)), false, true);
                this.update_selection_drag(gpui::point(px(50.0), px(36.0)));
                this.finish_selection_drag();

                let selections = this.doc.selection_set();
                assert_eq!(selections.len(), 4);
                let snapshot = this.doc.snapshot();
                let selected_rows = selections
                    .ranges(&snapshot)
                    .into_iter()
                    .filter(|range| range.start < range.end)
                    .map(|range| snapshot.text_range(range))
                    .collect::<Vec<_>>();
                assert_eq!(selected_rows, ["de", "xy", "34"]);
                assert!(this.doc.undo_selection());
                assert_eq!(this.doc.selection_set().len(), 1);
                assert_eq!(this.doc.cursor, Position::new(3, 1));
                assert!(!this.doc.undo_selection());
            });
        });
    }

    #[gpui::test]
    fn alt_click_adds_a_second_cursor_without_dragging(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, _cx| {
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(120.0),
                        height: px(80.0),
                    },
                });
                this.doc = Document::from_file("test.txt".into(), "abc\ndef\nghi", 1);
                this.doc.set_caret(Position::new(0, 1), false);

                this.begin_selection_drag(gpui::point(px(20.0), px(36.0)), false, true);
                this.finish_selection_drag();

                let snapshot = this.doc.snapshot();
                let ranges = this.doc.selection_set().ranges(&snapshot);
                assert_eq!(ranges.len(), 2);
                assert!(ranges.iter().all(|range| range.is_empty()));
                assert!(ranges.contains(&TextRange::new(
                    snapshot.position_to_byte(Position::new(0, 1)),
                    snapshot.position_to_byte(Position::new(0, 1)),
                )));
                assert!(ranges.contains(&TextRange::new(
                    snapshot.position_to_byte(Position::new(2, 2)),
                    snapshot.position_to_byte(Position::new(2, 2)),
                )));

                assert!(this.doc.undo_selection());
                assert_eq!(this.doc.selection_set().len(), 1);
                assert_eq!(this.doc.cursor, Position::new(0, 1));
            });
        });
    }

    #[gpui::test]
    fn configured_control_click_adds_a_second_cursor(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_multi_cursor_modifier = Some(MultiCursorModifier::Control);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(120.0),
                        height: px(80.0),
                    },
                });
                this.doc = Document::from_file("test.txt".into(), "abc\ndef", 1);
                this.doc.set_caret(Position::new(0, 1), false);

                let multi_cursor = multi_cursor_modifier_active(
                    this.prefs.multi_cursor_modifier(),
                    false,
                    true,
                    false,
                );
                this.begin_selection_drag(gpui::point(px(20.0), px(18.0)), false, multi_cursor);
                this.finish_selection_drag();
                assert_eq!(this.doc.selection_set().len(), 2);
            });
        });
    }

    #[gpui::test]
    fn dragging_selected_text_moves_it_but_clicking_inside_places_the_caret(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(120.0),
                        height: px(80.0),
                    },
                });
                this.doc = Document::from_file("test.txt".into(), "one two", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.doc.set_caret(Position::new(0, 3), true);

                assert!(this.begin_text_drag(gpui::point(px(10.0), px(0.0)), false, false));
                this.update_text_drag(gpui::point(px(20.0), px(0.0)));
                this.finish_text_drag(gpui::point(px(70.0), px(0.0)), cx);
                assert_eq!(this.doc.text(), " twoone");
                assert_eq!(this.doc.selected_text().as_deref(), Some("one"));
                this.doc.undo();
                assert_eq!(this.doc.text(), "one two");

                assert!(this.begin_text_drag(gpui::point(px(10.0), px(0.0)), false, false));
                this.finish_text_drag(gpui::point(px(10.0), px(0.0)), cx);
                assert_eq!(this.doc.text(), "one two");
                assert!(this.doc.selected_text().is_none());
            });
        });
    }

    #[gpui::test]
    fn drag_and_drop_setting_controls_selected_text_movement(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_drag_and_drop_selection = Some(false);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                this.metrics = (10.0, 18.0);
                this.gutter_width = 0.0;
                this.bounds = Some(gpui::Bounds {
                    origin: gpui::Point::default(),
                    size: gpui::Size {
                        width: px(120.0),
                        height: px(80.0),
                    },
                });
                this.doc = Document::from_file("test.txt".into(), "one two", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.doc.set_caret(Position::new(0, 3), true);
                assert!(!this.begin_text_drag(gpui::point(px(10.0), px(0.0)), false, false));
            });
        });
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_drag_and_drop_selection = Some(true);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert!(this.begin_text_drag(gpui::point(px(10.0), px(0.0)), false, false));
            });
        });
    }

    #[gpui::test]
    fn auto_close_and_auto_surround_preferences_change_typed_bracket_behavior(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_auto_close_brackets = Some(false);
                editor.editor_auto_surround = Some(true);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                this.doc = Document::from_file("test.rs".into(), "()", 1);
                this.doc.set_caret(Position::new(0, 1), false);
                this.handle_backspace(cx);
                assert_eq!(this.doc.text(), ")");

                this.doc = Document::from_file("test.rs".into(), "", 1);
                this.insert_printable("(", cx);
                assert_eq!(this.doc.text(), "(");

                this.doc = Document::from_file("test.rs".into(), ")", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.insert_printable(")", cx);
                assert_eq!(this.doc.text(), "))");

                this.doc = Document::from_file("test.rs".into(), "word", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.doc.set_caret(Position::new(0, 4), true);
                this.insert_printable("[", cx);
                assert_eq!(this.doc.text(), "[word]");
            });
        });

        cx.update(|cx| {
            install_editor_prefs(cx, |editor| {
                editor.editor_auto_close_brackets = Some(true);
                editor.editor_auto_surround = Some(false);
            });
        });
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                this.doc = Document::from_file("test.rs".into(), "()", 1);
                this.doc.set_caret(Position::new(0, 1), false);
                this.handle_backspace(cx);
                assert_eq!(this.doc.text(), "");

                this.doc = Document::from_file("test.rs".into(), "word", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.doc.set_caret(Position::new(0, 4), true);
                this.insert_printable("[", cx);
                assert_eq!(this.doc.text(), "[");

                this.doc = Document::from_file("test.rs".into(), ")", 1);
                this.doc.set_caret(Position::new(0, 0), false);
                this.insert_printable(")", cx);
                assert_eq!(this.doc.text(), ")");
                assert_eq!(this.doc.cursor, Position::new(0, 1));
            });
        });
    }

    #[gpui::test]
    fn helix_mode_routes_selection_actions_and_insert_input(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_editor_prefs(cx, |settings| {
                settings.editor_modal_mode = Some(EditorModalMode::Helix);
            });
        });
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.txt".into(), "abc", 1);
                this.apply_prefs(cx);
                assert!(this.helix.is_some());
                assert!(this.vim.is_none());
                let key_context = this.keymap_context();
                assert!(key_context_matches(
                    &key_context,
                    "EditorHelix && editor_mode == helix && modal_mode == select",
                ));

                assert!(this.handle_helix(HelixKey::Char('d'), cx));
                assert_eq!(this.doc.text(), "bc");
                assert_eq!(this.helix.as_ref().map(Helix::status), Some("HELIX SELECT"));

                assert!(this.handle_helix(HelixKey::Char('i'), cx));
                let key_context = this.keymap_context();
                assert!(key_context_matches(
                    &key_context,
                    "EditorHelix && editor_mode == helix && modal_mode == insert",
                ));
                this.insert_printable("x", cx);
                assert_eq!(this.doc.text(), "xbc");
                assert!(this.handle_helix(HelixKey::Escape, cx));
                assert_eq!(this.helix.as_ref().map(Helix::status), Some("HELIX SELECT"));
                assert_eq!(this.doc.selected_text().as_deref(), Some("x"));
            });
        });
    }

    #[gpui::test]
    fn typed_brackets_close_skip_and_auto_indent_on_enter(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.rs".into(), "", 1);
                this.insert_printable("{", cx);
                assert_eq!(this.doc.text(), "{}");
                assert_eq!(this.doc.cursor, Position::new(0, 1));

                this.insert_newline(cx);
                assert_eq!(this.doc.text(), "{\n  }");
                assert_eq!(this.doc.cursor, Position::new(1, 2));

                this.insert_printable("}", cx);
                assert_eq!(this.doc.text(), "{\n  }");
                assert_eq!(this.doc.cursor, Position::new(1, 3));
            });
        });
    }

    #[gpui::test]
    fn ordinary_typing_and_multiline_paste_use_secondary_cursors(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.txt".into(), "a b", 1);
                this.doc.set_caret(Position::new(0, 1), false);
                this.doc
                    .execute_edit(EditIntent::AddCursor(Position::new(0, 3)));

                this.insert_printable("x", cx);
                assert_eq!(this.doc.text(), "ax bx");

                this.doc = Document::from_file("test.txt".into(), "a b", 1);
                this.doc.set_caret(Position::new(0, 1), false);
                this.doc
                    .execute_edit(EditIntent::AddCursor(Position::new(0, 3)));
                this.paste_text("left\nright", cx);
                assert_eq!(this.doc.text(), "aleft bright");

                this.doc = Document::from_file("test.txt".into(), "one two", 1);
                this.doc.set_selection_set(SelectionSet::from_selections(
                    vec![
                        Selection {
                            anchor: Anchor::new(0, AnchorAffinity::Before),
                            head: Anchor::new(3, AnchorAffinity::After),
                        },
                        Selection {
                            anchor: Anchor::new(4, AnchorAffinity::Before),
                            head: Anchor::new(7, AnchorAffinity::After),
                        },
                    ],
                    0,
                ));
                assert_eq!(this.clipboard_selection_text().as_deref(), Some("one\ntwo"));
            });
        });
    }

    #[gpui::test]
    fn kill_ring_commands_cut_and_yank_through_the_editor_registry(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("test.txt".into(), "one two", 1);
                this.doc.set_caret(Position::new(0, 4), false);

                assert!(this
                    .dispatch_registered_command(labonair_editor::command_ids::KILL_RING_CUT, cx));
                assert_eq!(this.doc.text(), "one ");
                assert!(this
                    .dispatch_registered_command(labonair_editor::command_ids::KILL_RING_YANK, cx));
                assert_eq!(this.doc.text(), "one two");
            });
        });
    }

    #[gpui::test]
    fn vim_mode_routes_keys_and_edits(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.doc = Document::from_file("t.txt".into(), "hello world", 1);
                v.vim = Some(Vim::default());
                v.handle_vim(VimKey::Char('d'), cx);
                v.handle_vim(VimKey::Char('w'), cx);
                assert_eq!(v.doc.text(), "world");
                assert_eq!(v.vim.as_ref().unwrap().mode(), VimMode::Normal);
                for k in [VimKey::Char(':'), VimKey::Char('q'), VimKey::Enter] {
                    v.handle_vim(k, cx);
                }
            });
        });
    }
}
