// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Buffer edits, autosave, selection queries and clipboard/kill-ring commands.

use super::*;

impl EditorView {
    pub(super) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document)) {
        self.cursor_blink_on = true;
        let revision_before = self.editor_revision();
        let dirty_before = self.doc.is_dirty();
        f(&mut self.doc);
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
            if let Some(trigger) = self.signature_help_trigger() {
                self.request_signature_help(Some(trigger), cx);
            }
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Debounce autosave by replacing the previous delayed task. The task
    /// re-reads the setting and dirty state at execution time, so changing a
    /// setting or resolving a conflict cancels the pending write safely.
    pub(super) fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.auto_save() || !self.doc.is_dirty() || self.doc.path.is_none() {
            self.autosave = None;
            return;
        }
        let delay = self.prefs.auto_save_delay_ms();
        self.autosave = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.prefs.auto_save() && this.doc.is_dirty() {
                    this.save(cx);
                }
            });
        }));
    }

    pub(super) fn navigate(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        self.cursor_blink_on = true;
        self.execute_command(EditorCommand::Edit(EditIntent::Move { motion, extend }), cx);
        self.dismiss_language_popovers();
    }

    /// The current selection text, if any (for "Ask AI about Selection").
    pub fn selected_text(&self) -> Option<String> {
        self.doc.selected_text().filter(|s| !s.is_empty())
    }

    /// Byte range of the current primary selection for buffer-search scope.
    pub fn search_selection_range(&self) -> Option<TextRange> {
        let (start, end) = self.doc.selection()?;
        let snapshot = self.doc.snapshot();
        let range = TextRange::new(
            snapshot.position_to_byte(start),
            snapshot.position_to_byte(end),
        );
        (!range.is_empty()).then_some(range)
    }

    /// Toggle selection-limited matching for the active buffer-search query.
    pub fn toggle_search_selection_scope(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(search) = &self.find.search else {
            return false;
        };
        let selection_range = if search.query.selection_range.is_some() {
            None
        } else {
            let Some(selection_range) = search.selection_seed else {
                return false;
            };
            Some(selection_range)
        };
        let query = search.query.clone().with_selection_range(selection_range);
        let _ = self.search_set(query, cx);
        true
    }

    pub(super) fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.clipboard_selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.clipboard_selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.execute_command(EditorCommand::Edit(EditIntent::DeleteSelections), cx);
        }
    }

    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            if !text.is_empty() {
                self.paste_text(&text, cx);
            }
        }
    }

    pub(super) fn kill_ring_cut(&mut self, cx: &mut Context<Self>) {
        if !self.doc.can_edit() {
            return;
        }
        let snapshot = self.doc.snapshot();
        let text = self
            .doc
            .kill_to_line_end_ranges()
            .into_iter()
            .map(|range| snapshot.text_range(range))
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            return;
        }
        self.kill_ring.push(text);
        self.execute_command(EditorCommand::Edit(EditIntent::KillToLineEnd), cx);
    }

    pub(super) fn kill_ring_yank(&mut self, cx: &mut Context<Self>) {
        if !self.doc.can_edit() {
            return;
        }
        let Some(text) = self.kill_ring.yank() else {
            return;
        };
        let replacements = vec![text; self.doc.selection_set().len()];
        self.execute_command(
            EditorCommand::Edit(EditIntent::InsertMany(replacements)),
            cx,
        );
    }

    pub(super) fn clipboard_selection_text(&self) -> Option<String> {
        let snapshot = self.doc.snapshot();
        let selected = self
            .doc
            .selection_set()
            .ranges(&snapshot)
            .into_iter()
            .filter(|range| !range.is_empty())
            .map(|range| snapshot.text_range(range))
            .collect::<Vec<_>>();
        (!selected.is_empty()).then(|| selected.join("\n"))
    }

    pub(super) fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let selection_count = self.doc.selection_set().len();
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines = normalized
            .split('\n')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let replacements = if selection_count > 1 && lines.len() == selection_count {
            lines
        } else {
            vec![normalized; selection_count]
        };
        self.execute_command(
            EditorCommand::Edit(EditIntent::InsertMany(replacements)),
            cx,
        );
    }
}
