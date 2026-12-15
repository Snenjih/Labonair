// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippets-owned command metadata.

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandDescriptor, CommandIcon, ResultSchema, Scope,
};

use crate::command_ids;

/// Row action running the snippet `id` with its default execution mode.
pub fn run_snippet_action(id: &str) -> SubmenuAction {
    SubmenuAction::Run {
        id: command_ids::RUN,
        args: serde_json::json!({"snippet": id}),
        target: labonair_commands_core::CommandTarget::default(),
    }
}

pub fn snippets_submenu(
    rows: impl IntoIterator<Item = (String, String, String)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("snippets", "Snippets", CommandSubmenu::Snippets)
            .with_icon(CommandIcon::Command)
            .with_empty_hint("No snippets saved yet"),
        items: rows
            .into_iter()
            .map(|(id, title, mode)| {
                SubmenuItem::new(id.clone(), title, run_snippet_action(&id))
                    .with_subtitle(mode)
                    .with_search_terms(&["snippet", "code snippet"])
            })
            .collect(),
    }
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    let app_command = |id, title, access| {
        CommandDescriptor::new(id, title, "Snippets")
            .with_access(access)
            .with_scope(Scope::App)
            .with_result(ResultSchema::none())
    };
    let terminal_command = |id, title, access| {
        CommandDescriptor::new(id, title, "Snippets")
            .with_access(access)
            .with_scope(Scope::Terminal)
    };
    let snippet = || ArgSpec::required("snippet", ArgKind::String, "Saved snippet id");
    let vars = || ArgSpec::optional("vars", ArgKind::Object, "Snippet variable values");

    vec![
        terminal_command(command_ids::RUN, "Run Snippet", Access::Execute)
            .with_arg(snippet())
            .with_arg(vars())
            .with_arg(
                ArgSpec::optional("mode", ArgKind::String, "Execution mode override")
                    .with_enum(&["terminal", "silent"]),
            )
            .with_result(ResultSchema::object([("run", ResultSchema::string())])),
        terminal_command(command_ids::INSERT, "Insert Snippet", Access::Execute)
            .with_arg(snippet())
            .with_arg(vars())
            .with_result(ResultSchema::none()),
        app_command(command_ids::DUPLICATE, "Duplicate Snippet", Access::Change)
            .with_arg(snippet())
            .with_result(ResultSchema::object([("snippet", ResultSchema::string())])),
        app_command(command_ids::DELETE, "Delete Snippet", Access::Destructive)
            .confirms()
            .with_arg(snippet()),
        app_command(
            command_ids::DELETE_GROUP,
            "Delete Snippet Group",
            Access::Destructive,
        )
        .confirms()
        .with_arg(ArgSpec::required(
            "group",
            ArgKind::String,
            "Snippet group id",
        )),
        app_command(
            command_ids::CANCEL_RUN,
            "Cancel Snippet Run",
            Access::Change,
        )
        .with_arg(ArgSpec::required("run", ArgKind::String, "Snippet run id")),
    ]
}
