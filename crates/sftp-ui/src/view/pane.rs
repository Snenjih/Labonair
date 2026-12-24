// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Per-pane state: path, listing, selection, inline edit and marquee.

use crate::view::entries::{cmp_entries, Entry, SortDir, SortKey};
use gpui::UniformListScrollHandle;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditKind {
    Rename,
    NewFile,
    NewDir,
}

pub(crate) struct EditSlot {
    pub(super) kind: EditKind,
    /// Original path for a rename.
    pub(super) orig: Option<String>,
}

/// Transient rubber-band (marquee) selection drag, started by a mouse-down
/// in the empty area below the last row. `base` is the selection to union
/// the swept range into (the pre-drag selection when Cmd/Ctrl is held,
/// otherwise empty).
pub(crate) struct MarqueeState {
    pub(super) start_index: usize,
    pub(super) current_index: usize,
    pub(super) base: std::collections::BTreeSet<String>,
}

pub(crate) struct Pane {
    pub(super) path: String,
    pub(super) entries: Vec<Entry>,
    pub(super) show_hidden: bool,
    pub(super) loading: bool,
    pub(super) selected: std::collections::BTreeSet<String>,
    /// The synthetic `..` row holds focus. It is never part of `selected`, so
    /// no bulk operation can reach it.
    pub(super) up_focused: bool,
    /// Shift-click range base.
    pub(super) anchor: Option<String>,
    /// In-progress marquee drag, if any.
    pub(super) marquee: Option<MarqueeState>,
    /// Bumped on every load; a stale async response compares and bails.
    pub(super) generation: u64,
    pub(super) edit: Option<EditSlot>,
    pub(super) edit_buffer: String,
    /// Address-bar edit in progress.
    pub(super) path_editing: bool,
    pub(super) path_buffer: String,
    /// Inline name-filter box (toolbar search) is open.
    pub(super) search_open: bool,
    pub(super) search_query: String,
    /// Virtualised row-list scroll position.
    pub(super) scroll: UniformListScrollHandle,
    /// Column-header click sort — applied live in [`Pane::visible`], not at
    /// load time, so switching it never needs a re-list.
    pub(super) sort_col: SortKey,
    pub(super) sort_dir: SortDir,
    /// Destination paths of a just-completed enqueue — rows matching one of
    /// these get a brief landing highlight, cleared by a spawned timer.
    pub(super) flashing: std::collections::BTreeSet<String>,
}

impl Pane {
    /// Make `path` the only selected row.
    pub(crate) fn select_only(&mut self, path: &str) {
        self.up_focused = false;
        self.selected.clear();
        self.selected.insert(path.to_string());
        self.anchor = Some(path.to_string());
    }

    /// Focus the `..` row and drop every real selection.
    pub(crate) fn focus_up(&mut self) {
        self.up_focused = true;
        self.selected.clear();
        self.anchor = None;
    }

    pub(crate) fn new(path: String) -> Self {
        Self {
            path,
            entries: Vec::new(),
            show_hidden: false,
            loading: false,
            selected: std::collections::BTreeSet::new(),
            up_focused: false,
            anchor: None,
            marquee: None,
            generation: 0,
            edit: None,
            edit_buffer: String::new(),
            path_editing: false,
            path_buffer: String::new(),
            search_open: false,
            search_query: String::new(),
            scroll: UniformListScrollHandle::new(),
            sort_col: SortKey::default(),
            sort_dir: SortDir::default(),
            flashing: std::collections::BTreeSet::new(),
        }
    }

    pub(crate) fn visible(&self) -> Vec<&Entry> {
        let needle = self.search_query.trim().to_lowercase();
        let mut v: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
            .collect();
        v.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| cmp_entries(a, b, self.sort_col, self.sort_dir))
        });
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::entries::Entry;

    #[test]
    fn pane_visible_respects_hidden_toggle() {
        let mut p = Pane::new("/".to_string());
        let mk = |name: &str| Entry {
            name: name.to_string(),
            path: format!("/{name}"),
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: false,
        };
        p.entries = vec![mk(".hidden"), mk("visible"), mk("other")];
        assert_eq!(p.visible().len(), 2);
        p.show_hidden = true;
        assert_eq!(p.visible().len(), 3);
        p.search_query = "oth".to_string();
        assert_eq!(p.visible().len(), 1);
    }

    #[test]
    fn focusing_up_row_clears_real_selection_and_selecting_clears_it() {
        let mut pane = Pane::new("/a".to_string());
        pane.select_only("/a/x");
        pane.focus_up();
        assert!(pane.up_focused && pane.selected.is_empty() && pane.anchor.is_none());
        pane.select_only("/a/y");
        assert!(!pane.up_focused);
        assert_eq!(pane.selected.len(), 1);
    }
}
