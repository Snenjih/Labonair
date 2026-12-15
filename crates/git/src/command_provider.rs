// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git-owned command metadata.

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, ArgKind, ArgSemantics, ArgSpec, CommandDescriptor, CommandIcon, CommandId,
    ResultSchema, Scope,
};

pub const STAGE: CommandId = CommandId::new("git::Stage");
pub const UNSTAGE: CommandId = CommandId::new("git::Unstage");
pub const STAGE_ALL: CommandId = CommandId::new("git::StageAll");
pub const UNSTAGE_ALL: CommandId = CommandId::new("git::UnstageAll");
pub const DISCARD: CommandId = CommandId::new("git::Discard");
pub const DISCARD_ALL: CommandId = CommandId::new("git::DiscardAll");
pub const CLEAN: CommandId = CommandId::new("git::Clean");
pub const COMMIT: CommandId = CommandId::new("git::Commit");
pub const PULL: CommandId = CommandId::new("git::Pull");
pub const PUSH: CommandId = CommandId::new("git::Push");
pub const FETCH: CommandId = CommandId::new("git::Fetch");
pub const CHECKOUT: CommandId = CommandId::new("git::Checkout");
pub const SWITCH_BRANCH_COMMAND: CommandId = CommandId::new("git::SwitchBranch");
pub const CREATE_BRANCH: CommandId = CommandId::new("git::CreateBranch");
pub const DELETE_BRANCH: CommandId = CommandId::new("git::DeleteBranch");
pub const OPEN_COMMIT_DIFF: CommandId = CommandId::new("git::OpenCommitDiff");
pub const OPEN_STASH_DIFF: CommandId = CommandId::new("git::OpenStashDiff");
pub const OPEN_BRANCH_DIFF: CommandId = CommandId::new("git::OpenBranchDiff");
pub const CHERRY_PICK: CommandId = CommandId::new("git::CherryPick");
pub const COPY_HASH: CommandId = CommandId::new("git::CopyHash");

fn host_arg() -> ArgSpec {
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..ArgSpec::optional("host", ArgKind::String, "SSH host for a remote repository")
    }
}

fn repository_descriptor(id: CommandId, title: &str, access: Access) -> CommandDescriptor {
    CommandDescriptor::new(id, title, "Source Control")
        .with_access(access)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .with_arg(ArgSpec::optional(
            "repo",
            ArgKind::String,
            "Absolute repository path; defaults to the active project root",
        ))
        .with_arg(host_arg())
}

pub fn stage_descriptor() -> CommandDescriptor {
    repository_descriptor(STAGE, "Git: Stage", Access::Change).with_arg(ArgSpec::required(
        "paths",
        ArgKind::Array,
        "Non-empty repository-relative file paths",
    ))
}

pub fn unstage_descriptor() -> CommandDescriptor {
    repository_descriptor(UNSTAGE, "Git: Unstage", Access::Change).with_arg(ArgSpec::required(
        "paths",
        ArgKind::Array,
        "Non-empty repository-relative file paths",
    ))
}

pub fn stage_all_descriptor() -> CommandDescriptor {
    repository_descriptor(STAGE_ALL, "Git: Stage All", Access::Change).with_default_binding(
        "cmd-ctrl-y",
        Some(labonair_commands_core::CommandContext::Diff),
    )
}

pub fn unstage_all_descriptor() -> CommandDescriptor {
    repository_descriptor(UNSTAGE_ALL, "Git: Unstage All", Access::Change).with_default_binding(
        "cmd-ctrl-shift-y",
        Some(labonair_commands_core::CommandContext::Diff),
    )
}

pub fn discard_descriptor() -> CommandDescriptor {
    repository_descriptor(DISCARD, "Git: Discard", Access::Destructive)
        .confirms()
        .with_arg(ArgSpec::required(
            "paths",
            ArgKind::Array,
            "Non-empty repository-relative file paths",
        ))
}

pub fn discard_all_descriptor() -> CommandDescriptor {
    repository_descriptor(DISCARD_ALL, "Git: Discard All", Access::Destructive).confirms()
}

pub fn clean_descriptor() -> CommandDescriptor {
    repository_descriptor(CLEAN, "Git: Clean", Access::Destructive).confirms()
}

pub fn commit_descriptor() -> CommandDescriptor {
    repository_descriptor(COMMIT, "Git: Commit", Access::Change)
        .with_result(ResultSchema::object([("hash", ResultSchema::string())]))
        .with_arg(ArgSpec::required(
            "message",
            ArgKind::String,
            "Commit message",
        ))
        .with_arg(ArgSpec::optional(
            "amend",
            ArgKind::Boolean,
            "Replace the current commit",
        ))
}

pub fn pull_descriptor() -> CommandDescriptor {
    repository_descriptor(PULL, "Git: Pull", Access::Execute).with_arg(ArgSpec::optional(
        "remote",
        ArgKind::String,
        "Remote to pull from; defaults to the configured upstream",
    ))
}

pub fn push_descriptor() -> CommandDescriptor {
    repository_descriptor(PUSH, "Git: Push", Access::Destructive)
        .confirms()
        .with_arg(ArgSpec::optional(
            "remote",
            ArgKind::String,
            "Remote to push to; defaults to origin",
        ))
        .with_arg(ArgSpec::optional(
            "forcePush",
            ArgKind::Boolean,
            "Use --force-with-lease after the confirmation requirement is met",
        ))
}

pub fn fetch_descriptor() -> CommandDescriptor {
    repository_descriptor(FETCH, "Git: Fetch", Access::Execute).with_arg(ArgSpec::optional(
        "remote",
        ArgKind::String,
        "Remote to fetch from; defaults to all remotes",
    ))
}

pub fn checkout_descriptor() -> CommandDescriptor {
    repository_descriptor(CHECKOUT, "Git: Checkout", Access::Change).with_arg(ArgSpec::required(
        "ref",
        ArgKind::String,
        "Branch or revision to check out",
    ))
}

pub fn switch_branch_descriptor() -> CommandDescriptor {
    repository_descriptor(SWITCH_BRANCH_COMMAND, "Git: Switch Branch…", Access::Change)
        .with_search_terms(&["checkout branch", "switch git branch"])
        .with_icon(CommandIcon::GitBranch)
        .with_arg(ArgSpec::required("name", ArgKind::String, "Branch name"))
}

pub fn create_branch_descriptor() -> CommandDescriptor {
    repository_descriptor(CREATE_BRANCH, "Git: Create Branch", Access::Change)
        .with_arg(ArgSpec::required(
            "name",
            ArgKind::String,
            "New branch name",
        ))
        .with_arg(ArgSpec::optional(
            "from",
            ArgKind::String,
            "Branch or revision to create from",
        ))
        .with_arg(ArgSpec::optional(
            "checkout",
            ArgKind::Boolean,
            "Check out the new branch (defaults to true)",
        ))
}

pub fn delete_branch_descriptor() -> CommandDescriptor {
    repository_descriptor(DELETE_BRANCH, "Git: Delete Branch", Access::Destructive)
        .confirms()
        .with_arg(ArgSpec::required("name", ArgKind::String, "Branch name"))
        .with_arg(ArgSpec::optional(
            "forceDelete",
            ArgKind::Boolean,
            "Delete even when the branch is not fully merged",
        ))
}

pub fn open_graph_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("git::OpenGraph"),
        "Open Git Graph",
        "Source Control",
    )
    .with_search_terms(&["commit graph", "repository history"])
    .with_icon(CommandIcon::GitBranch)
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

fn repository_action_descriptor(id: CommandId, title: &str) -> CommandDescriptor {
    repository_descriptor(id, title, Access::Change)
}

pub fn open_commit_diff_descriptor() -> CommandDescriptor {
    repository_action_descriptor(OPEN_COMMIT_DIFF, "Git: Open Commit Diff")
        .with_arg(ArgSpec::required("hash", ArgKind::String, "Commit hash"))
}

pub fn open_stash_diff_descriptor() -> CommandDescriptor {
    repository_action_descriptor(OPEN_STASH_DIFF, "Git: Open Stash Diff")
        .with_arg(ArgSpec::required("hash", ArgKind::String, "Stash hash"))
}

pub fn open_branch_diff_descriptor() -> CommandDescriptor {
    repository_action_descriptor(OPEN_BRANCH_DIFF, "Git: Open Branch Diff")
        .with_arg(ArgSpec::required(
            "base",
            ArgKind::String,
            "Base branch or revision",
        ))
        .with_arg(ArgSpec::required(
            "head",
            ArgKind::String,
            "Head branch or revision",
        ))
}

pub fn cherry_pick_descriptor() -> CommandDescriptor {
    repository_action_descriptor(CHERRY_PICK, "Git: Cherry-pick Commit")
        .with_arg(ArgSpec::required("hash", ArgKind::String, "Commit hash"))
}

pub fn copy_hash_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(COPY_HASH, "Git: Copy Commit Hash", "Source Control")
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .with_arg(ArgSpec::required("hash", ArgKind::String, "Commit hash"))
}

/// Row action checking out the branch `name`.
pub fn switch_branch_action(name: &str) -> SubmenuAction {
    SubmenuAction::Run {
        id: SWITCH_BRANCH_COMMAND,
        args: serde_json::json!({"name": name}),
        target: labonair_commands_core::CommandTarget::default(),
    }
}

/// Reveals the source-control panel; executed by the workspace.
pub const FOCUS_SOURCE_CONTROL: CommandId = CommandId::new("git::FocusSourceControl");

/// The descriptor of [`FOCUS_SOURCE_CONTROL`].
pub fn focus_source_control_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        FOCUS_SOURCE_CONTROL,
        "Focus Source Control",
        "Source Control",
    )
    .with_search_terms(&["git panel", "version control", "git status"])
    .with_icon(CommandIcon::GitBranch)
    .with_access(Access::Change)
    .with_scope(Scope::Window)
}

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
