// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Registers the commands a loaded script contributes and the `init.lua` guidance command.

use gpui::App;

pub(crate) fn sync_script_commands(
    cx: &mut App,
    worker: labonair_scripting::ScriptWorker,
    actions: Vec<labonair_scripting::ScriptAction>,
) {
    use labonair_commands_core::{
        Access, ArgKind, ArgSpec, CommandDescriptor, CommandId, ResultSchema, Scope,
    };

    let mut contributions = Vec::new();
    for action in actions {
        let id = match CommandId::intern(&action.name) {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "invalid script action id; skipping");
                continue;
            }
        };
        let mut descriptor = CommandDescriptor::new(id, action.title, action.category)
            .with_access(Access::Execute)
            .with_scope(Scope::App)
            .with_result(ResultSchema::object([("queued", ResultSchema::boolean())]));
        let keywords = action
            .keywords
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        descriptor.search_terms = keywords.iter().map(|term| (*term).to_owned()).collect();
        descriptor.contexts = action
            .contexts
            .iter()
            .filter_map(|context| script_command_context(context))
            .collect();
        let mut invalid_args = false;
        if let Some(args) = action.args.as_object() {
            for (name, value) in args {
                let Some(spec) = value.as_str() else {
                    tracing::warn!(
                        command = action.name,
                        argument = name,
                        "invalid script action argument; skipping action"
                    );
                    invalid_args = true;
                    break;
                };
                let (kind, optional) = match spec.strip_suffix('?') {
                    Some(kind) => (kind, true),
                    None => (spec, false),
                };
                let kind = match kind {
                    "string" => ArgKind::String,
                    "number" => ArgKind::Number,
                    "integer" => ArgKind::Integer,
                    "boolean" => ArgKind::Boolean,
                    "object" => ArgKind::Object,
                    "array" => ArgKind::Array,
                    "any" => ArgKind::Any,
                    _ => {
                        tracing::warn!(
                            command = action.name,
                            argument = name,
                            "unknown script action argument type; skipping action"
                        );
                        invalid_args = true;
                        break;
                    }
                };
                descriptor = descriptor.with_arg(if optional {
                    ArgSpec::optional(name, kind, "")
                } else {
                    ArgSpec::required(name, kind, "")
                });
            }
        }
        if invalid_args {
            continue;
        }
        let callback_id = action.callback_id;
        let action_name = action.name;
        let worker = worker.clone();
        let handler: labonair_commands::Handler = std::rc::Rc::new(move |call, _cx| {
            match worker.invoke(callback_id.clone(), call.args) {
                Ok(callback) => {
                    drop(callback);
                    gpui::Task::ready(Ok(serde_json::json!({"queued": true})))
                }
                Err(error) => gpui::Task::ready(Err(
                    labonair_commands_core::CommandError::unavailable(error.to_string()),
                )),
            }
        });
        tracing::debug!(command = action_name, "staging user script command");
        contributions.push((descriptor, handler));
    }
    let mut commands = cx
        .try_global::<labonair_commands::Commands>()
        .cloned()
        .unwrap_or_default();
    if let Err(error) = commands.replace_runtime("user-script", contributions) {
        tracing::warn!(%error, "user script commands were not replaced");
        return;
    }
    cx.set_global(commands);
}

pub(crate) fn register_script_guidance(cx: &mut App) {
    let descriptor = labonair_scripting::command_provider::open_init_lua_descriptor();
    let init_file = labonair_filesystem::paths::config_dir().join("init.lua");
    let handler: labonair_commands::Handler = std::rc::Rc::new(move |_call, cx| {
        cx.reveal_path(&init_file);
        gpui::Task::ready(Ok(serde_json::json!({"opened": true})))
    });
    let mut commands = cx
        .try_global::<labonair_commands::Commands>()
        .cloned()
        .unwrap_or_default();
    if let Err(error) = commands.register_runtime("scripting-guidance", descriptor, handler) {
        tracing::warn!(%error, "could not register script guidance command");
    }
    cx.set_global(commands);
}

fn script_command_context(context: &str) -> Option<labonair_commands_core::CommandContext> {
    use labonair_commands_core::CommandContext;
    Some(match context {
        "Terminal" => CommandContext::Terminal,
        "Editor" => CommandContext::Editor,
        "EditorVim" => CommandContext::EditorVim,
        "EditorHelix" => CommandContext::EditorHelix,
        "EditorSnippetNext" => CommandContext::EditorSnippetNext,
        "EditorSnippetPrevious" => CommandContext::EditorSnippetPrevious,
        "CallHierarchyPicker" => CommandContext::CallHierarchyPicker,
        "Preview" => CommandContext::Preview,
        "Diff" => CommandContext::Diff,
        "Sftp" => CommandContext::Sftp,
        "Home" => CommandContext::Home,
        "SshTerminal" => CommandContext::SshTerminal,
        "Pane" => CommandContext::Pane,
        _ => return None,
    })
}
