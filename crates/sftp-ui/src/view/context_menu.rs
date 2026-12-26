// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Right-click context menu of the browser panes: the pure menu model
//! (what is offered for which target) and its rendering.

use super::clipboard::ClipMode;
use super::rows::*;
use crate::command_provider;
use crate::view::entries::{format_epoch, Entry};
use crate::view::pane::EditKind;
use crate::view::pane_view::PaneColors;
use crate::view::paths::parent_path;
use crate::view::{SftpView, Side};
use gpui::{App, Context, IntoElement, Window};
use labonair_ui_kit::{context_menu, IconName, MenuItem, Palette};
use labonair_util::size::format_bytes;
use serde_json::{json, Value};

/// Open right-click menu. `paths` are the targeted rows (the whole selection
/// when the clicked row was part of it); empty for a click on the background.
pub(crate) struct Menu {
    pub(super) side: Side,
    pub(super) paths: Vec<String>,
    /// Cursor anchor in window coordinates.
    pub(super) pos: gpui::Point<gpui::Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Open,
    NewFolder,
    NewFile,
    Rename,
    Duplicate,
    Copy,
    Cut,
    Paste,
    Delete,
    Transfer,
    CopyPath,
    CopyName,
    Permissions,
    Properties,
    EditRemote,
    Reveal,
    Terminal,
    Refresh,
    SelectAll,
}

/// What the menu is opened on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Background,
    File,
    Folder,
    /// More than one row.
    Many(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuRow {
    Separator,
    Action {
        action: MenuAction,
        label: String,
        enabled: bool,
    },
}

fn plural(n: usize) -> String {
    format!("{n} Items")
}

/// The rows offered for `target` on `side`. `can_paste` is whether the
/// clipboard holds something pasteable into this pane.
pub(crate) fn menu_rows(target: Target, side: Side, can_paste: bool) -> Vec<MenuRow> {
    use MenuAction::*;
    let remote = side == Side::Remote;
    let single = matches!(target, Target::File | Target::Folder);
    let on_rows = target != Target::Background;
    let mut rows = Vec::new();
    let action = |rows: &mut Vec<MenuRow>, a: MenuAction, label: &str, enabled: bool| {
        rows.push(MenuRow::Action {
            action: a,
            label: label.to_string(),
            enabled,
        });
    };
    let sep = |rows: &mut Vec<MenuRow>| rows.push(MenuRow::Separator);

    if single {
        action(&mut rows, Open, "Open", true);
        if remote && target == Target::File {
            action(&mut rows, EditRemote, "Edit Remote File", true);
        }
        sep(&mut rows);
    }
    if on_rows {
        let suffix = match target {
            Target::Many(n) => format!(" {}", plural(n)),
            _ => String::new(),
        };
        let transfer = if remote { "Download" } else { "Upload" };
        let dest = if remote { "Local" } else { "Remote" };
        if single {
            action(&mut rows, Rename, "Rename", true);
        }
        action(&mut rows, Duplicate, &format!("Duplicate{suffix}"), true);
        sep(&mut rows);
        action(&mut rows, Cut, &format!("Cut{suffix}"), true);
        action(&mut rows, Copy, &format!("Copy{suffix}"), true);
        action(&mut rows, Paste, "Paste", can_paste);
        sep(&mut rows);
        action(
            &mut rows,
            Transfer,
            &format!("{transfer}{suffix} to {dest}\u{2026}"),
            true,
        );
        sep(&mut rows);
        action(&mut rows, CopyPath, "Copy Path", true);
        action(&mut rows, CopyName, "Copy Name", true);
        if remote && single {
            sep(&mut rows);
            action(&mut rows, Permissions, "Permissions\u{2026}", true);
        }
        if single {
            action(&mut rows, Properties, "Properties\u{2026}", true);
        }
        sep(&mut rows);
    } else {
        action(&mut rows, NewFolder, "New Folder", true);
        action(&mut rows, NewFile, "New File", true);
        action(&mut rows, Paste, "Paste", can_paste);
        sep(&mut rows);
        action(&mut rows, SelectAll, "Select All", true);
        sep(&mut rows);
    }
    if on_rows {
        action(&mut rows, NewFolder, "New Folder", true);
        action(&mut rows, NewFile, "New File", true);
        sep(&mut rows);
    }
    if !remote && !matches!(target, Target::Many(_)) {
        action(&mut rows, Reveal, "Reveal in Finder", true);
    }
    if !matches!(target, Target::Many(_)) {
        action(&mut rows, Terminal, "Open Terminal Here", true);
    }
    sep(&mut rows);
    action(&mut rows, Refresh, "Refresh", true);
    if on_rows {
        sep(&mut rows);
        let label = match target {
            Target::Many(n) => format!("Delete {}\u{2026}", plural(n)),
            _ => "Delete\u{2026}".to_string(),
        };
        action(&mut rows, Delete, &label, true);
    }
    tidy_separators(rows)
}

/// Drops leading, trailing and repeated separators left by omitted groups.
fn tidy_separators(rows: Vec<MenuRow>) -> Vec<MenuRow> {
    let mut out: Vec<MenuRow> = Vec::with_capacity(rows.len());
    for row in rows {
        let after_separator = matches!(out.last(), None | Some(MenuRow::Separator));
        if row == MenuRow::Separator && after_separator {
            continue;
        }
        out.push(row);
    }
    if out.last() == Some(&MenuRow::Separator) {
        out.pop();
    }
    out
}

/// Header lines describing the targeted rows.
pub(crate) fn info_lines(entries: &[&Entry]) -> Vec<String> {
    match entries {
        [] => Vec::new(),
        [e] => {
            let kind = if e.is_symlink {
                "Link"
            } else if e.is_dir {
                "Folder"
            } else {
                "File"
            };
            let mut parts = vec![kind.to_string()];
            if !e.is_dir {
                parts.push(format_bytes(e.size));
            }
            if e.modified_at > 0 {
                parts.push(format!("Modified {}", format_epoch(e.modified_at)));
            }
            let mut lines = vec![e.name.clone(), parts.join(" \u{00b7} ")];
            if !e.permissions.is_empty() {
                lines.push(format!("Permissions {}", e.permissions));
            }
            lines
        }
        many => {
            let files: u64 = many.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
            let dirs = many.iter().filter(|e| e.is_dir).count();
            let mut line = format!("{} selected", plural(many.len()));
            if files > 0 {
                line.push_str(&format!(" \u{00b7} {}", format_bytes(files)));
            }
            if dirs > 0 {
                line.push_str(&format!(" \u{00b7} {dirs} folders"));
            }
            vec![line]
        }
    }
}

fn action_icon(action: MenuAction) -> Option<IconName> {
    use MenuAction::*;
    Some(match action {
        NewFolder => IconName::Folder,
        NewFile => IconName::File,
        Rename => IconName::Pencil,
        Duplicate | Copy | CopyPath | CopyName => IconName::Copy,
        Cut => IconName::Scissors,
        Transfer => IconName::Download,
        Properties => IconName::Info,
        EditRemote => IconName::Pencil,
        Reveal => IconName::FolderOpen,
        Terminal => IconName::Terminal,
        Refresh => IconName::RotateCw,
        Delete => IconName::Trash,
        _ => return None,
    })
}

fn action_keys(action: MenuAction) -> &'static [&'static str] {
    use MenuAction::*;
    match action {
        Rename => &["F2"],
        Duplicate => &["\u{2318}", "D"],
        Cut => &["\u{2318}", "X"],
        Copy => &["\u{2318}", "C"],
        Paste => &["\u{2318}", "V"],
        SelectAll => &["\u{2318}", "A"],
        NewFolder => &["\u{21e7}", "\u{2318}", "N"],
        Delete => &["\u{2318}", "\u{232b}"],
        Open => &["\u{21a9}"],
        _ => &[],
    }
}

impl SftpView {
    fn menu_entries(&self, menu: &Menu) -> Vec<Entry> {
        let pane = match menu.side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        menu.paths
            .iter()
            .filter_map(|p| pane.entries.iter().find(|e| &e.path == p).cloned())
            .collect()
    }

    fn can_paste(&self, side: Side) -> bool {
        self.clip
            .as_ref()
            .is_some_and(|c| c.mode == ClipMode::Copy || c.side == side)
            && (side == Side::Local || self.transfer_context().is_some())
    }

    fn run_menu_action(
        &mut self,
        side: Side,
        action: MenuAction,
        entries: &[Entry],
        cx: &mut Context<Self>,
    ) {
        use MenuAction::*;
        self.menu = None;
        self.set_active_pane(side, cx);
        let first = entries.first();
        let paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
        match action {
            Open => {
                if let Some(e) = first {
                    self.activate(side, e, true, cx);
                }
            }
            NewFolder => self.start_edit(side, EditKind::NewDir, cx),
            NewFile => self.start_edit(side, EditKind::NewFile, cx),
            Rename => self.start_edit(side, EditKind::Rename, cx),
            Duplicate => self.duplicate_selection(side, cx),
            Copy => self.clip_selection(side, ClipMode::Copy, cx),
            Cut => self.clip_selection(side, ClipMode::Cut, cx),
            Paste => self.paste(side, cx),
            Delete => self.dispatch_sftp_command(
                command_provider::DELETE,
                json!({ "side": side_key(side), "paths": paths }),
                cx,
            ),
            Transfer => {
                let dest = self.opposite_dir(side);
                self.enqueue(side, paths, dest, cx);
            }
            CopyPath => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(paths.join("\n")));
            }
            CopyName => {
                let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(names.join("\n")));
            }
            Permissions => {
                if let Some(e) = first {
                    self.open_perm_dialog(e, cx);
                }
            }
            Properties => {
                if let Some(e) = first {
                    self.open_props(e, cx);
                }
            }
            EditRemote => {
                if let Some(e) = first {
                    self.dispatch_sftp_command(
                        command_provider::OPEN_REMOTE_FILE,
                        json!({ "path": e.path.clone() }),
                        cx,
                    );
                }
            }
            Reveal => {
                let target = first.map_or_else(|| self.local.path.clone(), |e| e.path.clone());
                cx.reveal_path(std::path::Path::new(&target));
            }
            Terminal => {
                let cwd = match first {
                    Some(e) if e.is_dir => e.path.clone(),
                    Some(e) => parent_path(&e.path),
                    None => self.pane(side).path.clone(),
                };
                if side == Side::Remote {
                    let id = self.commands.new_ssh;
                    let args = json!({ "host": self.host_id.clone(), "cwd": cwd });
                    (self.commands.dispatch_app)(id, args, cx);
                } else {
                    let id = self.commands.new_terminal;
                    (self.commands.dispatch_app)(id, json!({ "cwd": cwd }), cx);
                }
            }
            Refresh => self.dispatch_sftp_command(command_provider::REFRESH, Value::Null, cx),
            SelectAll => self.select_all(side, cx),
        }
        cx.notify();
    }

    pub(crate) fn render_menu(&self, _c: PaneColors, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(menu) = self.menu.as_ref() else {
            return gpui::div().into_any_element();
        };
        let side = menu.side;
        let pos = menu.pos;
        let entries = self.menu_entries(menu);
        let target = match entries.as_slice() {
            [] => Target::Background,
            [e] if e.is_dir => Target::Folder,
            [_] => Target::File,
            many => Target::Many(many.len()),
        };
        let view = cx.entity();

        let mut items: Vec<MenuItem> = Vec::new();
        let lines = info_lines(&entries.iter().collect::<Vec<_>>());
        if !lines.is_empty() {
            for line in lines {
                items.push(MenuItem::label(line));
            }
            items.push(MenuItem::separator());
        }
        for (i, row) in menu_rows(target, side, self.can_paste(side))
            .into_iter()
            .enumerate()
        {
            match row {
                MenuRow::Separator => items.push(MenuItem::separator()),
                MenuRow::Action {
                    action,
                    label,
                    enabled,
                } => {
                    let v = view.clone();
                    let targets = entries.clone();
                    let mut item = MenuItem::new(format!("sftp-cm-{i}"), label)
                        .keybind(action_keys(action).iter().copied())
                        .disabled(!enabled)
                        .on_click(move |_ev, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.run_menu_action(side, action, &targets, cx)
                            });
                        });
                    if let Some(icon) = action_icon(action) {
                        item = item.icon(icon);
                    }
                    if action == MenuAction::Delete {
                        item = item.destructive();
                    }
                    items.push(item);
                }
            }
        }

        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(target: Target, side: Side, paste: bool) -> Vec<MenuAction> {
        menu_rows(target, side, paste)
            .into_iter()
            .filter_map(|r| match r {
                MenuRow::Action {
                    action, enabled, ..
                } if enabled => Some(action),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn background_offers_creation_and_paste_only() {
        let a = actions(Target::Background, Side::Local, true);
        for want in [
            MenuAction::NewFolder,
            MenuAction::NewFile,
            MenuAction::Paste,
            MenuAction::SelectAll,
        ] {
            assert!(a.contains(&want), "{want:?}");
        }
        for not in [MenuAction::Rename, MenuAction::Delete, MenuAction::Copy] {
            assert!(!a.contains(&not), "{not:?}");
        }
    }

    #[test]
    fn paste_is_disabled_without_clipboard() {
        assert!(!actions(Target::File, Side::Local, false).contains(&MenuAction::Paste));
    }

    #[test]
    fn single_remote_file_has_edit_permissions_and_properties() {
        let a = actions(Target::File, Side::Remote, false);
        for want in [
            MenuAction::EditRemote,
            MenuAction::Permissions,
            MenuAction::Properties,
            MenuAction::Rename,
        ] {
            assert!(a.contains(&want), "{want:?}");
        }
        assert!(!a.contains(&MenuAction::Reveal));
        assert!(!actions(Target::Folder, Side::Remote, false).contains(&MenuAction::EditRemote));
    }

    #[test]
    fn local_rows_reveal_and_never_show_permissions() {
        let a = actions(Target::Folder, Side::Local, false);
        assert!(a.contains(&MenuAction::Reveal));
        assert!(!a.contains(&MenuAction::Permissions));
    }

    #[test]
    fn many_rows_drop_single_item_actions_and_count_the_items() {
        let rows = menu_rows(Target::Many(3), Side::Local, false);
        let a = actions(Target::Many(3), Side::Local, false);
        for not in [
            MenuAction::Open,
            MenuAction::Rename,
            MenuAction::Properties,
            MenuAction::Reveal,
            MenuAction::Terminal,
        ] {
            assert!(!a.contains(&not), "{not:?}");
        }
        for want in [MenuAction::Copy, MenuAction::Cut, MenuAction::Delete] {
            assert!(a.contains(&want), "{want:?}");
        }
        assert!(rows.iter().any(|r| matches!(
            r,
            MenuRow::Action { action: MenuAction::Delete, label, .. } if label.contains("3 Items")
        )));
    }

    #[test]
    fn separators_never_lead_trail_or_double_up() {
        for target in [
            Target::Background,
            Target::File,
            Target::Folder,
            Target::Many(2),
        ] {
            for side in [Side::Local, Side::Remote] {
                let rows = menu_rows(target, side, true);
                assert!(!matches!(rows.first(), Some(MenuRow::Separator)));
                assert!(!matches!(rows.last(), Some(MenuRow::Separator)));
                assert!(!rows
                    .windows(2)
                    .any(|w| w[0] == MenuRow::Separator && w[1] == MenuRow::Separator));
            }
        }
    }

    fn entry(name: &str, size: u64, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            path: format!("/{name}"),
            size,
            modified_at: 0,
            created_at: 0,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link: false,
        }
    }

    #[test]
    fn info_describes_one_or_many_rows() {
        let f = entry("a.txt", 2048, false);
        let d = entry("d", 0, true);
        assert_eq!(info_lines(&[&f]), ["a.txt", "File \u{00b7} 2.0 KB"]);
        assert_eq!(
            info_lines(&[&f, &d]),
            ["2 Items selected \u{00b7} 2.0 KB \u{00b7} 1 folders"]
        );
        assert!(info_lines(&[]).is_empty());
    }
}
