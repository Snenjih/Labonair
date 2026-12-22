// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! View groups onto the one document.

use super::*;

impl EditorView {
    pub fn dispatch_command_invocation_in_group(
        &mut self,
        invocation: labonair_editor::command_provider::EditorCommandInvocation,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> Result<Option<labonair_editor::Position>, labonair_commands_core::CommandError> {
        let previous = self.active_group();
        if previous != group && !self.focus_editor_group(group) {
            return Err(labonair_commands_core::CommandError::no_target(
                "the editor group is no longer available",
            ));
        }
        let result = self.dispatch_command_invocation(invocation, cx);
        if previous != group {
            self.focus_editor_group(previous);
        }
        result
    }

    /// Dispatch an Editor command against `group` while preserving the view
    /// group that was focused before the command.
    pub fn dispatch_registered_command_in_group(
        &mut self,
        id: labonair_commands_core::CommandId,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> bool {
        let previous = self.active_group();
        if previous != group && !self.focus_editor_group(group) {
            return false;
        }
        let dispatched = self.dispatch_registered_command(id, cx);
        if previous != group {
            self.focus_editor_group(previous);
        }
        dispatched
    }

    pub(super) fn capture_active_editor_group_view(&mut self) -> EditorViewSession {
        let group = self.editor_groups.focused_group();
        let view = self.editor_group_view_snapshot(group);
        self.editor_group_views.insert(group, view.clone());
        view
    }

    pub(super) fn editor_group_view_snapshot(
        &self,
        group: labonair_editor::EditorGroupId,
    ) -> EditorViewSession {
        if group == self.editor_groups.focused_group() {
            return EditorViewSession {
                group_id: group.value(),
                scroll_top: self.scroll_top,
                scroll_left: self.scroll_left,
                folds: self.folds.clone(),
                selections: self.doc.selection_set(),
            };
        }
        let mut view = self
            .editor_group_views
            .get(&group)
            .cloned()
            .unwrap_or_else(|| EditorViewSession {
                group_id: group.value(),
                scroll_top: 0,
                scroll_left: 0,
                folds: Vec::new(),
                selections: SelectionSet::default(),
            });
        view.group_id = group.value();
        view.selections = self
            .doc
            .editor_group_selection(group)
            .unwrap_or(view.selections);
        view
    }

    pub(super) fn restore_editor_group_view(&mut self, group: labonair_editor::EditorGroupId) {
        let view = self
            .editor_group_views
            .get(&group)
            .cloned()
            .unwrap_or_else(|| EditorViewSession {
                group_id: group.value(),
                scroll_top: 0,
                scroll_left: 0,
                folds: Vec::new(),
                selections: self.doc.editor_group_selection(group).unwrap_or_default(),
            });
        self.scroll_top = view.scroll_top;
        self.scroll_visual_top = None;
        self.scroll_offset_y = 0.0;
        self.scroll_left = view.scroll_left;
        self.folds = view.folds;
        self.display_layout_cache = None;
        self.clamp_scroll();
    }

    pub(super) fn reset_editor_group_views(&mut self) {
        self.scroll_top = 0;
        self.scroll_visual_top = None;
        self.scroll_offset_y = 0.0;
        self.scroll_left = 0;
        self.folds.clear();
        self.editor_group_views.clear();
        let groups = self.editor_groups.groups();
        let focused = self.editor_groups.focused_group();
        self.doc.activate_editor_group_view(focused);
        self.doc.retain_editor_group_views(&groups);
        let selection = self.doc.selection_set();
        for group in groups {
            if group != focused {
                self.doc.create_editor_group_view(group);
                self.doc
                    .set_editor_group_selection(group, selection.clone());
            }
            self.editor_group_views.insert(
                group,
                EditorViewSession {
                    group_id: group.value(),
                    scroll_top: 0,
                    scroll_left: 0,
                    folds: Vec::new(),
                    selections: selection.clone(),
                },
            );
        }
        self.display_layout_cache = None;
    }

    /// Make `group` the focused view group: stash the live scroll / folds of
    /// the previous one and bring `group`'s back. `false` when it is already
    /// focused or unknown.
    pub(super) fn focus_editor_group(&mut self, group: labonair_editor::EditorGroupId) -> bool {
        if self.editor_groups.focused_group() == group {
            return false;
        }
        self.capture_active_editor_group_view();
        if self.editor_groups.focus(group).is_err() {
            return false;
        }
        self.doc.activate_editor_group_view(group);
        self.restore_editor_group_view(group);
        true
    }

    /// The focused view group (the one backing the interactive text area).
    pub fn active_group(&self) -> labonair_editor::EditorGroupId {
        self.editor_groups.focused_group()
    }

    /// The first (oldest) view group: the one the pane that created the
    /// editor shows.
    pub fn first_group(&self) -> labonair_editor::EditorGroupId {
        self.editor_groups.groups()[0]
    }

    pub fn group_count(&self) -> usize {
        self.editor_groups.group_count()
    }

    /// Focus a group from the Workspace (pane focus). Returns whether the
    /// focused group changed.
    pub fn focus_group(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.focus_editor_group(group);
        if changed {
            cx.notify();
        }
        changed
    }

    /// Add a view group seeded from the focused one (same scroll, folds and
    /// selections) and focus it; the Workspace shows it in a new pane. The
    /// document, its history and its dirty state stay shared.
    pub fn add_group(&mut self, cx: &mut Context<Self>) -> labonair_editor::EditorGroupId {
        let seed = self.capture_active_editor_group_view();
        let previous_group = self.active_group();
        let group = self.editor_groups.add();
        let mut view = seed;
        view.group_id = group.value();
        self.editor_group_views.insert(group, view);
        let mode = self
            .group_previews
            .get(&previous_group)
            .and_then(|state| state.mode);
        self.group_previews.insert(
            group,
            GroupPreview {
                mode,
                ..GroupPreview::default()
            },
        );
        self.doc.create_editor_group_view(group);
        self.doc.activate_editor_group_view(group);
        self.restore_editor_group_view(group);
        cx.notify();
        group
    }

    /// Drop a view group (its pane was closed). The last group stays.
    pub fn remove_group(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> bool {
        self.close_editor_group(group, cx)
    }

    pub(super) fn close_editor_group(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> bool {
        let previous_focus = self.editor_groups.focused_group();
        if previous_focus != group {
            self.capture_active_editor_group_view();
        }
        if self.editor_groups.remove(group).is_err() {
            return false;
        }
        let focused = self.editor_groups.focused_group();
        if focused != previous_focus {
            self.doc.activate_editor_group_view(focused);
            self.restore_editor_group_view(focused);
        }
        let groups = self.editor_groups.groups();
        self.doc.retain_editor_group_views(&groups);
        self.editor_group_views
            .retain(|view_group, _| groups.contains(view_group));
        self.group_previews
            .retain(|view_group, _| groups.contains(view_group));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn view_groups_share_one_document_with_independent_selections(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.doc = Document::from_file("a.rs".into(), "one two", 1);
                view.doc.set_caret(Position::new(0, 3), false);
                let first = view.active_group();
                let second = view.add_group(cx);
                assert_eq!(view.group_count(), 2);
                assert_eq!(view.active_group(), second);
                view.doc.set_caret(Position::new(0, 7), false);

                assert!(view.focus_group(first, cx));
                assert_eq!(view.doc.cursor, Position::new(0, 3));
                view.doc.execute_edit(EditIntent::Insert("x".into()));
                assert!(view.focus_group(second, cx));
                assert!(view.doc.is_dirty());
                assert!(view.doc.text().starts_with("onex"));

                assert!(view.remove_group(second, cx));
                assert_eq!(view.group_count(), 1);
                assert!(!view.remove_group(first, cx), "the last group stays");
            });
        });
    }
}
