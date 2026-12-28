// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the file manager area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{OrderedChoices as Ordered, Switch};
    vec![
        field!(
            file_manager.explorer_show_hidden_by_default,
            "explorerShowHiddenByDefault",
            Switch,
            "Explorer: show hidden files by default",
            "Show dotfiles in the sidebar explorer."
        ),
        field!(
            file_manager.explorer_indent_guides,
            "explorerIndentGuides",
            Switch,
            "Explorer: indent guides",
            "Draw thin vertical guides at each tree depth."
        ),
        field!(
            file_manager.explorer_sticky_ancestors,
            "explorerStickyAncestors",
            Switch,
            "Explorer: sticky ancestors",
            "Pin the scrolled-past ancestor folders above the tree."
        ),
        field!(
            file_manager.explorer_auto_reveal_active_file,
            "explorerAutoRevealActiveFile",
            Switch,
            "Explorer: reveal active file",
            "Scroll the tree to the file open in the active editor."
        ),
        field!(
            file_manager.explorer_fold_single_child_dirs,
            "explorerFoldSingleChildDirs",
            Switch,
            "Explorer: fold single-child folders",
            "Collapse a chain of folders with one child into one row."
        ),
        field!(
            file_manager.explorer_git_decorations,
            "explorerGitDecorations",
            Switch,
            "Explorer: Git decorations",
            "Tint changed files and show their status letter in the tree."
        ),
        field!(
            file_manager.scm_file_tree,
            "scmFileTree",
            Switch,
            "Source Control: file tree",
            "Show the change list as a directory tree instead of flat status groups."
        ),
        field!(
            file_manager.sftp_show_hidden_files,
            "sftpShowHiddenFiles",
            Switch,
            "SFTP: show hidden files",
            "Start each SFTP pane with dotfiles visible."
        ),
        field!(
            file_manager.sftp_show_up_folder,
            "sftpShowUpFolder",
            Switch,
            "SFTP: show '..' up-folder row",
            "Show a '..' row at the top of every non-root directory to walk up."
        ),
        field!(
            file_manager.sftp_zebra_striping,
            "sftpZebraStriping",
            Switch,
            "SFTP: zebra striping",
            "Alternate the row background in the SFTP file list."
        ),
        field!(
            file_manager.sftp_relative_times,
            "sftpRelativeTimes",
            Switch,
            "SFTP: relative times",
            "Show '13d ago' instead of an absolute timestamp in the file list."
        ),
        field!(
            file_manager.sftp_columns,
            "sftpColumns",
            Ordered(&SFTP_COLUMNS),
            "SFTP: columns",
            "Which metadata columns the SFTP browser shows, and in what order."
        ),
        field!(
            file_manager.sftp_quick_actions,
            "sftpQuickActions",
            Ordered(&SFTP_QUICK_ACTIONS),
            "SFTP: quick actions",
            "Which buttons the SFTP pane toolbars show, and in what order."
        ),
        field!(
            file_manager.explorer_quick_actions,
            "explorerQuickActions",
            Ordered(&EXPLORER_QUICK_ACTIONS),
            "Explorer: quick actions",
            "Which buttons the Explorer toolbar shows, and in what order."
        ),
    ]
}

const SFTP_COLUMNS: OrderedChoices = OrderedChoices {
    options: &[
        ("size", "Size"),
        ("modified", "Last modified"),
        ("created", "Created"),
        ("permissions", "Permissions"),
        ("type", "Type"),
    ],
    default: &["size", "modified", "permissions"],
    note: "Order also adjusts by dragging the column headers in the SFTP browser.",
};

const SFTP_QUICK_ACTIONS: OrderedChoices = OrderedChoices {
    options: &[
        ("edit-path", "Edit path"),
        ("search", "Filter files"),
        ("new-folder", "New folder"),
        ("new-file", "New file"),
        ("refresh", "Refresh"),
        ("toggle-hidden", "Show hidden files"),
        ("terminal", "Open terminal here"),
    ],
    default: &[
        "edit-path",
        "search",
        "refresh",
        "toggle-hidden",
        "terminal",
    ],
    note: "Hidden actions stay available in the context menu and the command palette.",
};

const EXPLORER_QUICK_ACTIONS: OrderedChoices = OrderedChoices {
    options: &[
        ("search", "Search"),
        ("new-file", "New file"),
        ("new-folder", "New folder"),
        ("refresh", "Refresh"),
        ("toggle-hidden", "Show hidden files"),
    ],
    default: &[
        "search",
        "new-file",
        "new-folder",
        "refresh",
        "toggle-hidden",
    ],
    note: "Hidden actions stay available in the context menu and the command palette.",
};

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_settings_content::file_manager::{
        default_explorer_quick_actions, default_sftp_columns, default_sftp_quick_actions,
        ExplorerQuickAction, SftpColumn, SftpQuickAction,
    };

    fn assert_mirrors(
        spec: &OrderedChoices,
        options: Vec<(&'static str, &'static str)>,
        default: Vec<&'static str>,
    ) {
        assert_eq!(spec.options, options.as_slice());
        assert_eq!(spec.default, default.as_slice());
    }

    #[test]
    fn option_sets_mirror_the_settings_content_enums() {
        assert_mirrors(
            &SFTP_QUICK_ACTIONS,
            SftpQuickAction::ALL
                .iter()
                .map(|a| (a.token(), a.label()))
                .collect(),
            default_sftp_quick_actions()
                .iter()
                .map(|a| a.token())
                .collect(),
        );
        assert_mirrors(
            &EXPLORER_QUICK_ACTIONS,
            ExplorerQuickAction::ALL
                .iter()
                .map(|a| (a.token(), a.label()))
                .collect(),
            default_explorer_quick_actions()
                .iter()
                .map(|a| a.token())
                .collect(),
        );
        assert_mirrors(
            &SFTP_COLUMNS,
            SftpColumn::ALL
                .iter()
                .map(|c| (c.token(), c.label()))
                .collect(),
            default_sftp_columns().iter().map(|c| c.token()).collect(),
        );
    }
}
