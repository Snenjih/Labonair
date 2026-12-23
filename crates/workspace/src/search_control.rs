// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Search behavior of the [`Workspace`]: resolves which surface the search
//! overlay drives and forwards buffer, scrollback and project search
//! operations to it.

use super::*;

impl Workspace {
    /// Which surface the `Cmd+F` search overlay targets for the
    /// active tab.
    pub(crate) fn active_search_target(&self, cx: &App) -> SearchTarget {
        if self.active_editor_slot(cx).is_some() {
            SearchTarget::Editor
        } else if self.active_pane_view(cx).is_some() {
            SearchTarget::Terminal
        } else {
            SearchTarget::Unavailable
        }
    }

    /// One-line pre-fill for the search overlay (editor selection only).
    pub(crate) fn search_seed(&self, cx: &App) -> Option<String> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|e| e.read(cx).search_seed())
    }

    /// Original active-buffer selection captured when the search overlay opens.
    pub(crate) fn search_selection_range(&self, cx: &App) -> Option<TextRange> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|editor| editor.read(cx).search_selection_range())
    }

    /// Active range for the Editor-owned buffer-search selection toggle.
    pub(crate) fn search_selection_scope(&self, cx: &App) -> Option<TextRange> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|editor| editor.read(cx).search_selection_scope())
    }

    /// Current `(match_index, total)` for the active Editor buffer query.
    pub(crate) fn buffer_search_count(&self, cx: &App) -> Option<(usize, usize)> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .map(|editor| editor.read(cx).search_count())
    }

    /// Toggle the Editor-owned buffer-search selection scope.
    pub(crate) fn toggle_search_selection_scope(&mut self, cx: &mut Context<Self>) -> bool {
        let id = self.tabs.read(cx).active_id();
        let Some(editor) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() else {
            return false;
        };
        editor.update(cx, |editor, cx| editor.toggle_search_selection_scope(cx))
    }

    /// Start / update the search against whichever surface the active tab owns.
    /// Returns `(current_1_based, total)`; `None` when the tab is not searchable.
    pub(crate) fn search_set(
        &mut self,
        query: SearchQuery,
        cx: &mut Context<Self>,
    ) -> Option<Result<(usize, usize), SearchError>> {
        self.project_search.cancel();
        let id = self.tabs.read(cx).active_id();
        if let Some(e) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            return Some(e.update(cx, |e, cx| e.search_set(query, cx)));
        }
        let view = self.active_pane_view(cx)?;
        Some(Ok(view.update(cx, |v, cx| {
            v.search_set(&query.text, query.case_sensitive_for_matching(), cx)
        })))
    }

    /// Saved editor file paths in the active space for the open-files search
    /// filter. Unsaved buffers have no filesystem path to pass to the provider.
    fn open_editor_paths_in_active_space(&self, cx: &App) -> Vec<std::path::PathBuf> {
        let active_space = self.spaces.read(cx).active_id();
        self.tabs
            .read(cx)
            .tabs_in_space(active_space)
            .into_iter()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .filter_map(|tab| self.editors.get(&self.editor_slot_for_tab(tab.id)))
            .filter_map(|editor| editor.read(cx).path())
            .collect()
    }

    /// Search the project for the active editor.
    pub(crate) fn project_search_set(
        &mut self,
        query: ProjectSearchQuery,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let tab_id = self.tabs.read(cx).active_id();
        let slot = self.editor_slot_for_tab(tab_id);
        let editor = self.editors.get(&slot).cloned()?;
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        let open_files = if query.options.only_open_files {
            self.open_editor_paths_in_active_space(cx)
        } else {
            Vec::new()
        };
        self.project_search
            .start(slot, editor, query, root, open_files, cx);
        Some(())
    }

    pub(crate) fn load_project_multibuffer(
        &mut self,
        hits: Vec<ProjectSearchHit>,
        callback: impl FnOnce(Result<MultiBuffer, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        self.project_search
            .load_multibuffer(root, hits, callback, cx);
    }

    pub(crate) fn save_project_multibuffer(
        &self,
        requests: Vec<MultiBufferSaveRequest>,
        callback: impl FnOnce(Result<MultiBufferSaveOutcome, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        self.project_search
            .save_multibuffer(root, requests, callback, cx);
    }

    pub(crate) fn project_search_snapshot(&self, cx: &App) -> Option<ProjectSearchSnapshot> {
        self.project_search.snapshot(cx)
    }

    pub(crate) fn project_search_move(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> Option<ProjectSearchHit> {
        let hit = self.project_search.move_selection(delta, cx);
        if hit.is_some() {
            cx.notify();
        }
        hit
    }

    /// Open a selected project result through the canonical file route and
    /// move the Editor caret to its reported line/column.
    pub(crate) fn open_project_search_hit(
        &mut self,
        hit: ProjectSearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.filesystem_root(cx).map(std::path::PathBuf::from) else {
            labonair_notifications::notify_err::<()>(
                "Open search result",
                Err("No filesystem root is available for this workspace.".to_string()),
                cx,
            );
            return;
        };
        let path = match root_safe_path(&root, std::path::Path::new(&hit.path)) {
            Ok(path) => path,
            Err(error) => {
                labonair_notifications::notify_err::<()>("Open search result", Err(error), cx);
                return;
            }
        };
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
        let id = self.tabs.read(cx).active_id();
        if let Some(editor) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            editor.update(cx, |editor, cx| {
                editor.goto_position(
                    Position::new(hit.line.saturating_sub(1) as usize, hit.start_column),
                    cx,
                )
            });
        }
    }

    /// Step to the next / previous match. Returns `(current, total)`.
    pub(crate) fn search_step(
        &mut self,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> Option<Result<(usize, usize), SearchError>> {
        let id = self.tabs.read(cx).active_id();
        if let Some(e) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            return Some(e.update(cx, |e, cx| e.search_step(forward, cx)));
        }
        let view = self.active_pane_view(cx)?;
        Some(Ok(view.update(cx, |v, cx| v.search_step(forward, cx))))
    }

    /// Forward Editor-owned replacement actions without exposing the document
    /// or its mutable structures to Workspace.
    pub(crate) fn search_replace_one(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<Result<bool, SearchError>> {
        let id = self.tabs.read(cx).active_id();
        let editor = self.editors.get(&self.editor_slot_for_tab(id)).cloned()?;
        Some(editor.update(cx, |editor, cx| editor.search_replace_one(replacement, cx)))
    }

    pub(crate) fn search_replace_all(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<Result<usize, SearchError>> {
        let id = self.tabs.read(cx).active_id();
        let editor = self.editors.get(&self.editor_slot_for_tab(id)).cloned()?;
        Some(editor.update(cx, |editor, cx| editor.search_replace_all(replacement, cx)))
    }

    /// Replace matches from the active project search in matching open editor
    /// buffers. Each buffer change is one Editor-owned undoable transaction;
    /// closed files remain untouched until the project result view can review
    /// and save cross-file changes safely.
    pub(crate) fn search_can_replace(&self, cx: &App) -> bool {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .is_some_and(|editor| editor.read(cx).search_can_replace())
    }

    /// Clear search state on the active surface and pinned project-search owner.
    pub(crate) fn search_end(&mut self, cx: &mut Context<Self>) {
        let active_id = self.tabs.read(cx).active_id();
        let active = self
            .editors
            .get(&self.editor_slot_for_tab(active_id))
            .cloned();
        let owner = self.project_search.end();
        if let Some(editor) = &owner {
            editor.update(cx, |e, cx| e.search_close(cx));
        }
        if let Some(editor) = active.filter(|active| Some(active) != owner.as_ref()) {
            editor.update(cx, |e, cx| e.search_close(cx));
        }
        if let Some(view) = self.active_pane_view(cx) {
            view.update(cx, |v, cx| v.search_end(cx));
        }
    }
}
