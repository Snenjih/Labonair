// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Active pane, location, directory navigation, keyboard list movement and sorting.

use super::clipboard::ClipMode;
use super::drag_ghost::*;
use super::pane_layout;
use super::rows::*;
use crate::command_provider;
use crate::view::connection::Conn;
use crate::view::entries::{Entry, SortDir, SortKey};
use crate::view::pane::{EditKind, Pane};
use crate::view::paths::{is_filesystem_root, parent_path};
use crate::view::{SftpEvent, SftpLocation, SftpView, Side};
use gpui::{Context, KeyDownEvent, ScrollStrategy, Window};
use serde_json::json;

impl SftpView {
    /// The pane the user last focused and the directory it shows.
    pub fn active_location(&self) -> SftpLocation {
        let pane = match self.active_pane {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        SftpLocation::new(self.active_pane, &pane.path)
    }

    /// Navigate `side` to `path` (a breadcrumb click elsewhere in the shell).
    pub fn navigate_to(&mut self, side: Side, path: String, cx: &mut Context<Self>) {
        self.set_active_pane(side, cx);
        self.navigate(side, path, cx);
    }

    pub(crate) fn set_active_pane(&mut self, side: Side, cx: &mut Context<Self>) {
        self.active_pane = side;
        self.publish_location(cx);
    }

    fn publish_location(&mut self, cx: &mut Context<Self>) {
        let location = self.active_location();
        if self.published_location.as_ref() != Some(&location) {
            self.published_location = Some(location.clone());
            cx.emit(SftpEvent::LocationChanged(location));
        }
    }

    pub(crate) fn pane(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.local,
            Side::Remote => &mut self.remote,
        }
    }

    /// Column-header click: switches the pane's sort column, or toggles
    /// direction when the same column is clicked again.
    pub(crate) fn toggle_sort(&mut self, side: Side, col: SortKey, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        if pane.sort_col == col {
            pane.sort_dir = pane.sort_dir.toggled();
        } else {
            pane.sort_col = col;
            pane.sort_dir = SortDir::Asc;
        }
        cx.notify();
    }

    pub(crate) fn navigate(&mut self, side: Side, path: String, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        pane.path = path;
        pane.selected.clear();
        pane.anchor = None;
        pane.up_focused = false;
        pane.edit = None;
        pane.path_editing = false;
        self.publish_location(cx);
        self.reload(side, cx);
    }

    pub(crate) fn go_up(&mut self, side: Side, cx: &mut Context<Self>) {
        let up = match side {
            Side::Local => {
                let p = std::path::Path::new(&self.local.path);
                p.parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| self.local.path.clone())
            }
            Side::Remote => parent_path(&self.remote.path),
        };
        self.navigate(side, up, cx);
    }

    /// Whether the synthetic `..` row is currently shown above `side`'s
    /// entries (mirrors the condition in [`Self::render_list`]) — needed so
    /// arrow-key scroll-into-view targets the right virtualised row index.
    pub(crate) fn shows_up_row(&self, side: Side) -> bool {
        let pane = match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        self.show_up_folder
            && pane.search_query.trim().is_empty()
            && !is_filesystem_root(side, &pane.path)
    }

    /// Move the single-row keyboard selection by `delta` within `side`'s
    /// visible entries, clamping at the ends, and scroll it into view.
    fn move_list_selection(&mut self, side: Side, delta: isize, cx: &mut Context<Self>) {
        let up_offset = usize::from(self.shows_up_row(side));
        let pane = self.pane(side);
        let visible: Vec<String> = pane.visible().into_iter().map(|e| e.path.clone()).collect();
        if visible.is_empty() {
            return;
        }
        if pane.up_focused {
            if delta < 0 {
                return;
            }
            let first = visible[0].clone();
            pane.select_only(&first);
            pane.scroll
                .scroll_to_item(up_offset, ScrollStrategy::Center);
            cx.notify();
            return;
        }
        let current = pane.selected.iter().next().cloned();
        let cur_idx = current.and_then(|p| visible.iter().position(|v| *v == p));
        let next_idx = match cur_idx {
            Some(i) => {
                let n = i as isize + delta;
                if n < 0 && up_offset == 1 {
                    pane.focus_up();
                    pane.scroll.scroll_to_item(0, ScrollStrategy::Center);
                    cx.notify();
                    return;
                }
                if n < 0 || n as usize >= visible.len() {
                    return;
                }
                n as usize
            }
            None => {
                if delta > 0 {
                    0
                } else {
                    visible.len() - 1
                }
            }
        };
        let path = visible[next_idx].clone();
        pane.select_only(&path);
        pane.scroll
            .scroll_to_item(next_idx + up_offset, ScrollStrategy::Center);
        cx.notify();
    }

    /// `Enter` on the keyboard-selected row — same activation path as a
    /// double-click.
    fn activate_selected(&mut self, side: Side, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        if pane.up_focused {
            self.set_active_pane(side, cx);
            self.go_up(side, cx);
            return;
        }
        let Some(path) = pane.selected.iter().next().cloned() else {
            return;
        };
        let Some(entry) = pane.entries.iter().find(|e| e.path == path).cloned() else {
            return;
        };
        self.activate(side, &entry, true, cx);
    }

    /// Keyboard navigation for the file list itself (arrows / Enter / F2 /
    /// Delete / Backspace / Tab) — a no-op whenever an inline edit, the
    /// address bar, the search box, or a dialog/menu currently owns input.
    pub(crate) fn on_list_key(
        &mut self,
        side: Side,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key == "escape" && active_row_drag(cx).is_some() {
            cx.stop_active_drag(window);
            return;
        }
        if self.menu.is_some()
            || self.perm.is_some()
            || self.props.is_some()
            || self.confirm_delete.is_some()
        {
            return;
        }
        {
            let pane = self.pane(side);
            if pane.edit.is_some() || pane.path_editing || pane.search_open {
                return;
            }
        }
        // Dropped/failed connection: Enter reconnects (same as the Retry button).
        if side == Side::Remote
            && matches!(self.conn, Conn::Error)
            && ev.keystroke.key == "enter"
            && !ev.keystroke.modifiers.modified()
        {
            self.connect(cx);
            return;
        }
        let mods = ev.keystroke.modifiers;
        if mods.platform && !mods.alt && !mods.control {
            match (ev.keystroke.key.as_str(), mods.shift) {
                ("c", false) => self.clip_selection(side, ClipMode::Copy, cx),
                ("x", false) => self.clip_selection(side, ClipMode::Cut, cx),
                ("v", false) => self.paste(side, cx),
                ("d", false) => self.duplicate_selection(side, cx),
                ("a", false) => self.select_all(side, cx),
                ("backspace", false) => self.delete_selection(side, cx),
                ("n", true) => self.start_edit(side, EditKind::NewDir, cx),
                ("up", false) => self.go_up(side, cx),
                ("down", false) => self.activate_selected(side, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        match ev.keystroke.key.as_str() {
            "up" => self.move_list_selection(side, -1, cx),
            "down" => self.move_list_selection(side, 1, cx),
            "enter" => self.activate_selected(side, cx),
            "backspace" => self.go_up(side, cx),
            "f2" => self.start_edit(side, EditKind::Rename, cx),
            "delete" => self.delete_selection(side, cx),
            "tab" => {
                let next = pane_layout::tab_target(self.pane_layout, side);
                self.set_active_pane(next, cx);
                window.focus(&self.focus_for(next));
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn delete_selection(&mut self, side: Side, cx: &mut Context<Self>) {
        let paths = self.selection_paths(side);
        if paths.is_empty() {
            return;
        }
        self.dispatch_sftp_command(
            command_provider::DELETE,
            json!({ "side": side_key(side), "paths": paths }),
            cx,
        );
    }

    pub(crate) fn toggle_hidden(&mut self, side: Side, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        pane.show_hidden = !pane.show_hidden;
        cx.notify();
    }

    pub(crate) fn toggle_search(&mut self, side: Side, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        pane.search_open = !pane.search_open;
        if !pane.search_open {
            pane.search_query.clear();
        }
        cx.notify();
    }

    pub(crate) fn activate(
        &mut self,
        side: Side,
        entry: &Entry,
        dbl: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_active_pane(side, cx);
        if entry.is_parent_link {
            if dbl {
                self.go_up(side, cx);
            } else {
                self.pane(side).focus_up();
                cx.notify();
            }
            return;
        }
        self.pane(side).select_only(&entry.path);
        if entry.is_dir {
            if dbl {
                let target = entry
                    .symlink_target
                    .clone()
                    .filter(|_| entry.is_symlink)
                    .unwrap_or_else(|| entry.path.clone());
                self.navigate(side, target, cx);
            }
        } else if dbl {
            match side {
                Side::Local => (self.commands.dispatch_app)(
                    self.commands.open_local_file,
                    json!({ "path": entry.path }),
                    cx,
                ),
                Side::Remote => self.dispatch_sftp_command(
                    command_provider::OPEN_REMOTE_FILE,
                    json!({ "path": entry.path }),
                    cx,
                ),
            }
        }
        cx.notify();
    }

    /// Current directory of the pane opposite `from`.
    pub(crate) fn opposite_dir(&self, from: Side) -> String {
        match from {
            Side::Local => self.remote.path.clone(),
            Side::Remote => self.local.path.clone(),
        }
    }

    /// Reload one pane after a transfer landed a file in it.
    pub fn reload_side(&mut self, remote: bool, cx: &mut Context<Self>) {
        self.reload(if remote { Side::Remote } else { Side::Local }, cx);
    }
}
