// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git-owned command metadata.

use labonair_command_palette_core::{
    CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu, PaletteAction,
    SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};

/// Palette action owner name of the source-control capability.
pub const PALETTE_OWNER: &str = "source-control";
const SWITCH_BRANCH: &str = "switch-branch";

/// Row action checking out the branch `name`.
pub fn switch_branch_action(name: &str) -> SubmenuAction {
    SubmenuAction::Owner(PaletteAction::new(PALETTE_OWNER, SWITCH_BRANCH).with_arg(name))
}

/// Decode a [`switch_branch_action`] into the branch name.
pub fn decode_switch_branch(action: &PaletteAction) -> Option<&str> {
    action
        .is(PALETTE_OWNER, SWITCH_BRANCH)
        .then(|| action.arg(0))
        .flatten()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GitCommandProvider;

pub fn branches_submenu(rows: impl IntoIterator<Item = (String, bool, bool)>) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("git-branches", "Branches", CommandSubmenu::GitBranches)
            .with_icon(CommandIcon::GitBranch)
            .with_empty_hint("No repository detected"),
        items: rows
            .into_iter()
            .map(|(name, current, remote)| {
                SubmenuItem::new(name.clone(), name.clone(), switch_branch_action(&name))
                    .with_search_terms(&["branch", "checkout", "git branch"])
                    .with_subtitle_opt(remote.then(|| "remote".to_string()))
                    .active(current)
            })
            .collect(),
    }
}

impl CommandProvider for GitCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(CommandId::OpenGitGraph, "Open Git Graph", "Source Control")
                .with_search_terms(&["commit graph", "repository history"])
                .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::FocusSourceControl,
                "Focus Source Control",
                "Source Control",
            )
            .with_search_terms(&["git panel", "version control", "git status"])
            .with_icon(CommandIcon::GitBranch),
            CommandDescriptor::new(
                CommandId::GitSwitchBranch,
                "Git: Switch Branch…",
                "Source Control",
            )
            .with_search_terms(&["checkout branch", "switch git branch"])
            .with_icon(CommandIcon::GitBranch)
            .with_submenu(CommandSubmenu::GitBranches),
        ]
    }
}
