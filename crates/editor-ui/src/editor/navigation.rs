// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Session restore, cursor navigation and navigation history.

use super::*;

impl EditorView {
    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.doc.path.clone()
    }

    /// Capture only editor-owned state. Workspace persists the returned value
    /// as an opaque typed child of its tab snapshot.
    pub fn session_snapshot(&self) -> EditorSessionSnapshot {
        let path = self
            .doc
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let id_value = path.clone().unwrap_or_else(|| "untitled".to_string());
        let id = EditorSessionId::new(id_value).unwrap_or_default();
        let mut snapshot = EditorSessionSnapshot::new(id, path);
        snapshot.language = self.doc.language.label().to_string();
        // One pane = one view: persist the focused group only (ADR 0002).
        let focused = self.editor_groups.focused_group();
        snapshot.active_group = focused.value();
        snapshot.views = vec![self.editor_group_view_snapshot(focused)];
        snapshot.search = self.find.search.as_ref().map(|search| search.query.clone());
        if self.doc.is_dirty() {
            snapshot.recovery =
                self.doc
                    .path
                    .as_ref()
                    .map(|path| labonair_editor::UnsavedBufferRecovery {
                        path: path.to_string_lossy().into_owned(),
                        content: self.doc.text(),
                    });
        }
        snapshot
    }

    /// Queue a session payload from Workspace. It is applied after the next
    /// load, when selections and folds can be clamped against real content.
    pub fn set_pending_session(&mut self, snapshot: EditorSessionSnapshot) {
        self.pending_session = Some(snapshot);
    }

    pub(super) fn apply_pending_session(&mut self) {
        let Some(snapshot) = self.pending_session.take() else {
            return;
        };
        let path = self
            .doc
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        if snapshot.file_path != path {
            return;
        }
        if let Some(language) = Language::from_label(&snapshot.language) {
            self.doc.set_language(language);
        }
        self.recovery_prompt = snapshot.recovery.clone();
        // Session data is untrusted at this boundary. A restored editor is
        // always one pane: keep the focused group's view and drop the rest
        // (older payloads may carry several groups).
        let group = labonair_editor::EditorGroupId::new(snapshot.active_group.max(1));
        self.editor_groups = labonair_editor::EditorGroups::new(group);
        self.editor_group_views.clear();
        self.doc.create_editor_group_view(group);
        let view = snapshot
            .views
            .into_iter()
            .find(|view| view.group_id == group.value())
            .unwrap_or_else(|| EditorViewSession {
                group_id: group.value(),
                scroll_top: 0,
                scroll_left: 0,
                folds: Vec::new(),
                selections: self.doc.editor_group_selection(group).unwrap_or_default(),
            });
        self.doc
            .set_editor_group_selection(group, view.selections.clone());
        self.editor_group_views.insert(group, view);
        self.doc.activate_editor_group_view(group);
        self.doc.retain_editor_group_views(&[group]);
        self.restore_editor_group_view(group);
        self.find.search = snapshot.search.map(|query| {
            let selection_seed = query
                .selection_range
                .or_else(|| self.search_selection_range());
            EditorSearch {
                query,
                selection_seed,
                matches: Vec::new(),
                active: None,
                error: None,
            }
        });
        self.clamp_scroll();
        self.refresh_matches();
    }

    /// Zero-based primary caret position for typed command composition.
    pub fn cursor_position(&self) -> Position {
        self.doc.cursor
    }

    pub fn can_navigate_history_back(&self) -> bool {
        self.navigation_history.can_back()
    }

    pub fn can_navigate_history_forward(&self) -> bool {
        self.navigation_history.can_forward()
    }

    pub fn is_dirty(&self) -> bool {
        self.doc.is_dirty()
    }

    /// Language state for the palette's language page.
    pub fn language_picker(&self) -> labonair_editor::command_provider::EditorLanguagePicker {
        let status = &self.lsp.snapshot;
        labonair_editor::command_provider::EditorLanguagePicker {
            current: self.doc.language,
            detected: self
                .doc
                .file_path()
                .map(Language::from_path)
                .unwrap_or(Language::PlainText),
            server: language_service_controls_available(status).then(|| {
                labonair_editor::command_provider::LanguageServerPickerRow {
                    name: status.server.as_str().to_string(),
                    status: language_service_status_label(status.status).to_string(),
                    active: matches!(
                        status.status,
                        LanguageServiceRuntimeStatus::Starting
                            | LanguageServiceRuntimeStatus::Running
                    ),
                }
            }),
        }
    }

    /// Document symbols for the palette "Go to Symbol" / outline page.
    pub fn document_symbols(&self) -> Vec<labonair_editor::DocumentSymbol> {
        if let Some(symbols) = self.lsp.state.snapshot().document_symbols {
            return symbols;
        }
        let snapshot = self.doc.snapshot();
        labonair_editor::document_symbols(self.syntax.language(), &snapshot)
    }

    /// Current revision-bound diagnostics for the Editor-owned diagnostics
    /// palette page. Display severity settings do not filter this result list.
    pub fn diagnostics(&self) -> Vec<labonair_editor::Diagnostic> {
        self.lsp.state.snapshot().diagnostics
    }

    /// Move the caret to the start of `line0` (0-based, clamped) and scroll it
    /// into view — palette symbol jump.
    pub(crate) fn goto_line(&mut self, line0: usize, cx: &mut Context<Self>) {
        self.navigate_to_position(Position::new(line0, 0), cx);
    }

    /// Move the caret to a project-search hit. While a newly opened file is
    /// still loading, retain the position and apply it after the load commits.
    pub fn goto_position(&mut self, position: Position, cx: &mut Context<Self>) {
        if matches!(self.doc.file_state(), FileState::Loading) {
            self.pending_navigation = Some(position);
            return;
        }
        self.pending_lsp_navigation = None;
        self.navigate_to_position(position, cx);
    }

    /// Move to an LSP UTF-16 position, retaining it until the target document
    /// finishes loading when Workspace has just opened the result file.
    pub fn goto_lsp_position(&mut self, position: LspPosition, cx: &mut Context<Self>) {
        if matches!(self.doc.file_state(), FileState::Loading) {
            self.pending_lsp_navigation = Some(position);
            return;
        }
        self.pending_lsp_navigation = None;
        let buffer_position = position.to_position(&self.doc.snapshot());
        self.navigate_to_position(buffer_position, cx);
    }

    pub(super) fn navigation_location(&self) -> NavigationLocation {
        NavigationLocation::new(self.doc.cursor, self.scroll_top, self.scroll_left)
    }

    pub(super) fn navigate_to_position(&mut self, position: Position, cx: &mut Context<Self>) {
        if matches!(self.doc.file_state(), FileState::Loading) {
            self.pending_navigation = Some(position);
            return;
        }
        self.pending_navigation = None;
        let from = self.navigation_location();
        let snapshot = self.doc.snapshot();
        let line = position.line.min(snapshot.line_count().saturating_sub(1));
        let column = position.column.min(snapshot.line_len(line));
        self.doc.set_caret(Position::new(line, column), false);
        self.ensure_cursor_visible(cx);
        self.navigation_history
            .record_transition(from, self.navigation_location());
        self.cursor_blink_on = true;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub(super) fn navigate_history_back(&mut self, cx: &mut Context<Self>) {
        if let Some(location) = self.navigation_history.back() {
            self.restore_navigation_location(location, cx);
        }
    }

    pub(super) fn navigate_history_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(location) = self.navigation_history.forward() {
            self.restore_navigation_location(location, cx);
        }
    }

    pub(super) fn restore_navigation_location(
        &mut self,
        location: NavigationLocation,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.doc.snapshot();
        let line = location
            .position
            .line
            .min(snapshot.line_count().saturating_sub(1));
        let column = location.position.column.min(snapshot.line_len(line));
        self.doc.set_caret(Position::new(line, column), false);
        self.scroll_top = location.scroll_top;
        self.scroll_visual_top = None;
        self.scroll_offset_y = 0.0;
        self.scroll_left = location.scroll_left;
        self.ensure_cursor_visible(cx);
        self.cursor_blink_on = true;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub fn title(&self) -> String {
        let base = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "Untitled".to_string());
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn manual_language_mode_restores_from_editor_session(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, _cx| {
                view.doc = Document::from_file("notes.txt".into(), "fn main() {}", 1);
                let mut session = view.session_snapshot();
                session.language = "Rust".to_owned();
                view.set_pending_session(session);

                view.apply_pending_session();
                view.resync_syntax();

                assert_eq!(view.doc.language, Language::Rust);
                assert_eq!(view.syntax.language(), Language::Rust);
            });
        });
    }

    #[gpui::test]
    fn registered_navigation_commands_restore_and_branch_location_history(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file(
                    "test.rs".into(),
                    "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight",
                    1,
                );
                this.goto_line(2, cx);
                this.goto_line(5, cx);
                assert_eq!(this.cursor_position(), Position::new(5, 0));

                assert!(this.dispatch_registered_command(labonair_editor::command_ids::GO_BACK, cx));
                assert_eq!(this.cursor_position(), Position::new(2, 0));
                assert!(this.dispatch_registered_command(labonair_editor::command_ids::GO_FORWARD, cx));
                assert_eq!(this.cursor_position(), Position::new(5, 0));

                assert!(this.dispatch_registered_command(labonair_editor::command_ids::GO_BACK, cx));
                this.goto_line(7, cx);
                assert!(this.dispatch_registered_command(labonair_editor::command_ids::GO_BACK, cx));
                assert_eq!(this.cursor_position(), Position::new(2, 0));
                assert!(this.dispatch_registered_command(labonair_editor::command_ids::GO_FORWARD, cx));
                assert_eq!(this.cursor_position(), Position::new(7, 0));
            });
        });
    }
}
