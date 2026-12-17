// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Loads, merges, validates and live-reloads `keymap.json`, and
//! feeds the result into [`crate::menu::apply_keymap`] plus the
//! `KeybindDisplay` GPUI global the command palette and panel-toggle
//! tooltips read to show effective bindings.
//!
//! The keymap module owns loading, merging, validation and recovery. This file
//! only adapts its immutable snapshot to GPUI bindings, display hints, and the
//! existing filesystem watcher.

use gpui::{App, Task};
use labonair_command_palette_core::KeybindDisplay;
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{CommandDescriptor, CommandResult};
use labonair_keymap::file::{self, EffectiveBinding, KeymapBlock, KeymapFile, ValidationIssue};
use serde_json::Value;

#[derive(Clone, Default)]
struct ScriptKeymap(
    KeymapFile,
    std::collections::BTreeMap<(String, String), usize>,
);

impl gpui::Global for ScriptKeymap {}

#[derive(Default)]
struct KeymapReloadGeneration(u64);

impl gpui::Global for KeymapReloadGeneration {}

fn begin_keymap_reload(cx: &mut App) -> u64 {
    let generation = cx
        .try_global::<KeymapReloadGeneration>()
        .map_or(1, |current| current.0.saturating_add(1));
    cx.set_global(KeymapReloadGeneration(generation));
    generation
}

fn is_current_keymap_reload(cx: &App, generation: u64) -> bool {
    cx.try_global::<KeymapReloadGeneration>()
        .is_some_and(|current| current.0 == generation)
}

/// Installs validated, runtime-only key bindings collected from `init.lua`.
pub fn init_script_keymap(cx: &mut App, bindings: Vec<Value>) {
    let mut blocks = Vec::new();
    let mut source_lines = std::collections::BTreeMap::new();
    for binding in bindings {
        let line = binding.get("line").and_then(Value::as_u64);
        let Some(key) = binding.get("key").and_then(Value::as_str) else {
            tracing::warn!(?line, "skipping script key binding without a string key");
            continue;
        };
        let Some(action_value) = binding.get("command") else {
            tracing::warn!(
                key,
                ?line,
                "skipping script key binding without a command or explicit null unbind"
            );
            continue;
        };
        let action = match action_value {
            Value::String(action) if !action.trim().is_empty() => Some(action.clone()),
            Value::Null => None,
            _ => {
                tracing::warn!(
                    key,
                    ?line,
                    "skipping script key binding with an invalid command"
                );
                continue;
            }
        };
        if key.trim().is_empty() {
            tracing::warn!(
                ?line,
                "skipping script key binding with an empty key or command"
            );
            continue;
        }
        if let (Some(line), Some(action)) = (line, action.as_ref()) {
            source_lines.insert((key.to_owned(), action.clone()), line as usize);
        }
        let mut params = std::collections::BTreeMap::new();
        if action.is_some() {
            if let Some(args) = binding.get("args") {
                if !args.is_null() {
                    if !args.is_object() {
                        tracing::warn!(
                            key,
                            ?line,
                            "skipping script key binding with non-object arguments"
                        );
                        continue;
                    }
                    params.insert(key.to_owned(), args.clone());
                }
            }
        }
        blocks.push(KeymapBlock {
            bindings: vec![(key.to_owned(), action)],
            params,
            ..KeymapBlock::default()
        });
    }
    cx.set_global(ScriptKeymap(KeymapFile(blocks), source_lines));
    let lines = cx.global::<ScriptKeymap>().1.clone();
    labonair_keymap_ui::set_script_binding_lines(cx, lines);
}

/// Replace the runtime Script keymap and notify the app's keymap observer.
pub fn update_script_keymap(cx: &mut App, bindings: Vec<Value>) {
    init_script_keymap(cx, bindings);
}

/// The current validation issues from the last `keymap.json` (re)load — for a
/// settings-window banner to surface. Empty when the file is missing, empty,
/// or fully valid.
pub fn last_issues() -> Vec<ValidationIssue> {
    file::last_issues()
}

/// Derive the command-keyed display snapshot used by all UI surfaces. The map
/// is context-agnostic by design: it picks the first effective binding for
/// each command.
fn display_map(
    effective: &[EffectiveBinding],
    descriptors: &[CommandDescriptor],
) -> KeybindDisplay {
    let mut by_command = descriptors
        .iter()
        .map(|descriptor| (descriptor.id, None))
        .collect::<std::collections::HashMap<_, _>>();
    // A mode-only key is not a shortcut the palette or tooltips can promise.
    for binding in effective
        .iter()
        .filter(|binding| binding.mode.is_none() && binding.params.is_none())
    {
        if let Some(command) =
            labonair_keymap::runtime::command_among(&binding.action, descriptors.iter())
        {
            by_command.entry(command).and_modify(|current| {
                if current.is_none() {
                    *current = Some(binding.keystrokes.clone());
                }
            });
        }
    }
    KeybindDisplay { by_command }
}

/// Load, merge, bind and publish the display global — the single entry point
/// called at startup and on live-reload.
pub(crate) fn reload_and_apply(cx: &mut App) -> Task<Result<(), String>> {
    let generation = begin_keymap_reload(cx);
    let descriptors = cx.global::<Commands>().descriptors().to_vec();
    let script_layer = cx.try_global::<ScriptKeymap>().cloned().unwrap_or_default();
    let script = script_layer.0.clone();
    for block in &script.0 {
        for (key, action) in &block.bindings {
            let Some(action) = action else { continue };
            if labonair_keymap::runtime::command_among(action, descriptors.iter()).is_none() {
                let line = script_layer.1.get(&(key.clone(), action.clone()));
                tracing::warn!(
                    key,
                    action,
                    ?line,
                    "script binding refers to an unknown command; skipped"
                );
            }
        }
    }
    let user_text = cx
        .background_executor()
        .spawn(async move { std::fs::read_to_string(file::user_keymap_path()).ok() });
    cx.spawn(async move |cx| {
        let user_text = user_text.await;
        cx.update(|cx| {
            if !is_current_keymap_reload(cx, generation) {
                return;
            }
            let snapshot = labonair_keymap::adapter::load_descriptors_with_script_source(
                descriptors.iter(),
                &script,
                user_text.as_deref(),
            );
            let effective = snapshot.effective_bindings;
            crate::menu::apply_keymap(cx, &effective, &descriptors);
            cx.set_global(display_map(&effective, &descriptors));
        })
        .map_err(|error| error.to_string())
    })
}

/// Start the live fs-watch on `keymap.json` and reload
/// when runtime commands change. Call once at startup, after the first
/// [`reload_and_apply`].
pub(crate) fn watch(cx: &mut App) {
    cx.observe_global::<labonair_commands::Commands>(move |cx| {
        reload_and_apply(cx).detach_and_log_err(cx);
    })
    .detach();
    cx.observe_global::<ScriptKeymap>(move |cx| {
        reload_and_apply(cx).detach_and_log_err(cx);
    })
    .detach();
    labonair_settings::watch_file(cx, file::user_keymap_path(), move |cx| {
        reload_and_apply(cx).detach_and_log_err(cx);
    });
}

pub(crate) fn effective_bindings_for_app(
    descriptors: &[CommandDescriptor],
    cx: &App,
    user_text: Option<&str>,
) -> Vec<EffectiveBinding> {
    let script = cx
        .try_global::<ScriptKeymap>()
        .map_or_else(KeymapFile::default, |script| script.0.clone());
    labonair_keymap::adapter::load_descriptors_with_script_source_readonly(
        descriptors.iter(),
        &script,
        user_text,
    )
    .effective_bindings
}

pub(crate) fn keymap_list_rows(cx: &App, user_text: Option<&str>) -> Value {
    Value::Array(labonair_keymap::command_provider::binding_rows(
        effective_bindings_for_app(cx.global::<Commands>().descriptors(), cx, user_text),
    ))
}

pub(crate) fn keymap_list_handler(
    source: impl Fn(&mut App, Option<&str>) -> CommandResult + 'static,
) -> Handler {
    keymap_list_handler_with_reader(source, |cx| {
        cx.background_executor()
            .spawn(async move { std::fs::read_to_string(file::user_keymap_path()).ok() })
    })
}

fn keymap_list_handler_with_reader(
    source: impl Fn(&mut App, Option<&str>) -> CommandResult + 'static,
    read_user_keymap: impl Fn(&mut App) -> Task<Option<String>> + 'static,
) -> Handler {
    let source = std::rc::Rc::new(source);
    let read_user_keymap = std::rc::Rc::new(read_user_keymap);
    std::rc::Rc::new(move |_call, cx| {
        let source = source.clone();
        let user_text = read_user_keymap(cx);
        cx.spawn(async move |cx| {
            let user_text = user_text.await;
            cx.update(|cx| source(cx, user_text.as_deref()))
                .map_err(|error| labonair_commands_core::CommandError::failed(error.to_string()))?
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use labonair_commands::{dispatch, CommandServices, Commands};
    use labonair_commands_core::{Actor, CommandId, CommandTarget};

    /// `effective_bindings()` always includes the shipped default asset's
    /// bindings when no user `keymap.json` exists in this process's config
    /// dir (CI/test environments don't have one).
    #[test]
    fn effective_bindings_include_defaults() {
        let default = file::parse_keymap_jsonc(file::default_asset()).unwrap();
        let descriptors = crate::commands::test_command_descriptors();
        let effective =
            labonair_keymap::adapter::load_descriptors(descriptors.iter()).effective_bindings;
        let default_actions: std::collections::BTreeSet<&str> = default
            .0
            .iter()
            .flat_map(|b| b.bindings.iter())
            .filter_map(|(_, a)| a.as_deref())
            .filter(|name| {
                labonair_keymap::runtime::command_among(name, descriptors.iter()).is_some()
            })
            .collect();
        let effective_actions: std::collections::BTreeSet<&str> = effective
            .iter()
            .map(|binding| binding.action.as_str())
            .filter(|name| {
                labonair_keymap::runtime::command_among(name, descriptors.iter()).is_some()
            })
            .collect();
        for action in default_actions {
            assert!(
                effective_actions.contains(action),
                "default action {action} missing from effective bindings"
            );
        }
    }

    #[test]
    fn effective_pane_direction_defaults_use_vim_keys() {
        let descriptors = crate::commands::test_command_descriptors();
        let effective =
            labonair_keymap::adapter::load_descriptors(descriptors.iter()).effective_bindings;
        use labonair_workspace::command_ids as pane;

        let has_binding = |command: CommandId, keystrokes: &str| {
            effective.iter().any(|binding| {
                binding.action == command.action_name() && binding.keystrokes == keystrokes
            })
        };
        for (command, keystrokes) in [
            (pane::PANE_FOCUS_LEFT, "alt-h"),
            (pane::PANE_FOCUS_DOWN, "alt-j"),
            (pane::PANE_FOCUS_UP, "alt-k"),
            (pane::PANE_FOCUS_RIGHT, "alt-l"),
            (pane::PANE_MOVE_LEFT, "alt-shift-h"),
            (pane::PANE_MOVE_DOWN, "alt-shift-j"),
            (pane::PANE_MOVE_UP, "alt-shift-k"),
            (pane::PANE_MOVE_RIGHT, "alt-shift-l"),
            (pane::PANE_RESIZE_LEFT, "ctrl-alt-shift-h"),
            (pane::PANE_RESIZE_DOWN, "ctrl-alt-shift-j"),
            (pane::PANE_RESIZE_UP, "ctrl-alt-shift-k"),
            (pane::PANE_RESIZE_RIGHT, "ctrl-alt-shift-l"),
        ] {
            assert!(has_binding(command, keystrokes), "missing {keystrokes}");
        }
        let primary = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let split_prefix = format!("{primary}-k");
        for (command, keystrokes) in [
            (pane::PANE_SPLIT_LEFT, format!("{split_prefix} h")),
            (pane::PANE_SPLIT_DOWN, format!("{split_prefix} j")),
            (pane::PANE_SPLIT_UP, format!("{split_prefix} k")),
            (pane::PANE_SPLIT_RIGHT, format!("{split_prefix} l")),
        ] {
            assert!(has_binding(command, &keystrokes), "missing {keystrokes}");
        }
        for (command, keystrokes) in [
            (pane::PANE_SPLIT_LEFT, format!("{split_prefix} left")),
            (pane::PANE_SPLIT_UP, format!("{split_prefix} up")),
            (pane::PANE_SPLIT_RIGHT, format!("{primary}-\\")),
            (pane::PANE_SPLIT_DOWN, format!("{primary}-shift-\\")),
            (pane::PANE_FOCUS_LEFT, format!("{primary}-alt-left")),
            (pane::PANE_FOCUS_RIGHT, format!("{primary}-alt-right")),
            (pane::PANE_FOCUS_UP, format!("{primary}-alt-up")),
            (pane::PANE_FOCUS_DOWN, format!("{primary}-alt-down")),
            (pane::PANE_MOVE_LEFT, format!("{primary}-alt-shift-left")),
            (pane::PANE_MOVE_RIGHT, format!("{primary}-alt-shift-right")),
            (pane::PANE_MOVE_UP, format!("{primary}-alt-shift-up")),
            (pane::PANE_MOVE_DOWN, format!("{primary}-alt-shift-down")),
        ] {
            assert!(!has_binding(command, &keystrokes), "obsolete {keystrokes}");
        }
    }

    fn run_keymap_list(cx: &mut TestAppContext) -> Value {
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task = dispatch(
                cx,
                labonair_keymap::command_provider::LIST,
                Value::Null,
                Actor::User,
                CommandTarget::default(),
            );
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        receiver
            .try_recv()
            .expect("keymap list answered")
            .expect("keymap list succeeded")
    }

    #[gpui::test]
    fn keymap_list_reflects_a_changed_binding_without_restart(cx: &mut TestAppContext) {
        let terminal = CommandDescriptor::new(
            CommandId::new("tab::NewTerminal"),
            "New Terminal",
            "Workspace",
        )
        .with_access(labonair_commands_core::Access::Change)
        .with_scope(labonair_commands_core::Scope::Window);
        let mut commands = Commands::default();
        commands
            .register(
                terminal,
                std::rc::Rc::new(|_, _| Task::ready(Ok(Value::Null))),
            )
            .expect("register keymap action");
        commands
            .register(
                labonair_keymap::command_provider::list_descriptor(),
                keymap_list_handler_with_reader(
                    |cx, user_text| Ok(keymap_list_rows(cx, user_text)),
                    |_| Task::ready(Some("[]".to_string())),
                ),
            )
            .expect("register keymap list");
        cx.update(|cx| {
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
            init_script_keymap(
                cx,
                vec![serde_json::json!({
                    "key": "ctrl-alt-shift-f12",
                    "command": "tab::NewTerminal",
                    "args": {}
                })],
            );
        });

        let before = run_keymap_list(cx);
        assert!(before.as_array().expect("bindings").iter().any(|binding| {
            binding["keystrokes"] == "ctrl-alt-shift-f12"
                && binding["command"] == "tab::NewTerminal"
        }));

        cx.update(|cx| {
            update_script_keymap(
                cx,
                vec![serde_json::json!({
                    "key": "ctrl-alt-shift-f11",
                    "command": "tab::NewTerminal",
                    "args": {}
                })],
            );
        });
        let after = run_keymap_list(cx);
        let bindings = after.as_array().expect("bindings");
        assert!(bindings.iter().any(|binding| {
            binding["keystrokes"] == "ctrl-alt-shift-f11"
                && binding["command"] == "tab::NewTerminal"
        }));
        assert!(!bindings.iter().any(|binding| {
            binding["keystrokes"] == "ctrl-alt-shift-f12"
                && binding["command"] == "tab::NewTerminal"
        }));
    }

    #[gpui::test]
    fn older_keymap_reload_generation_is_not_current(cx: &mut TestAppContext) {
        let (older, newer) = cx.update(|cx| {
            let older = begin_keymap_reload(cx);
            let newer = begin_keymap_reload(cx);
            (older, newer)
        });
        cx.update(|cx| {
            assert!(!is_current_keymap_reload(cx, older));
            assert!(is_current_keymap_reload(cx, newer));
        });
    }

    #[test]
    fn default_keymaps_use_only_current_action_names() {
        let registered: std::collections::BTreeSet<&str> =
            crate::commands::test_command_descriptors()
                .iter()
                .map(|descriptor| descriptor.id.action_name())
                .collect();
        let default_actions = file::default_asset_actions();
        assert!(!default_actions.is_empty());
        for action in &default_actions {
            assert!(
                registered.contains(action.as_str()),
                "default keymap uses non-current action `{action}`"
            );
        }
    }

    #[test]
    fn display_map_omits_unshifted_defaults() {
        let descriptors = labonair_workspace::command_descriptors();
        let effective =
            labonair_keymap::adapter::load_descriptors(descriptors.iter()).effective_bindings;
        let map = display_map(&effective, &descriptors);
        let expected_toggle_sidebar = if cfg!(target_os = "macos") {
            "cmd-b"
        } else {
            "ctrl-b"
        };
        assert_eq!(
            map.by_command
                .get(&labonair_workspace::command_ids::SIDEBAR_TOGGLE),
            Some(&Some(expected_toggle_sidebar.to_string()))
        );
    }

    #[gpui::test]
    fn script_bindings_are_installed_as_the_highest_runtime_layer(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|_, app| {
            let descriptors = crate::commands::test_command_descriptors();
            init_script_keymap(
                app,
                vec![serde_json::json!({
                    "key": "ctrl-alt-1",
                    "command": "tab::NewTerminal",
                    "args": {}
                })],
            );
            let effective = effective_bindings_for_app(&descriptors, app, Some("[]"));
            assert!(effective.iter().any(|binding| {
                binding.keystrokes == "ctrl-alt-1"
                    && binding.action == "tab::NewTerminal"
                    && binding.source == labonair_keymap::file::KeybindSource::Script
            }));
        });
    }

    #[gpui::test]
    fn script_unbinds_remove_shipped_bindings(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|_, app| {
            let descriptors = crate::commands::test_command_descriptors();
            let key = if cfg!(target_os = "macos") {
                "cmd-t"
            } else {
                "ctrl-t"
            };
            init_script_keymap(app, vec![serde_json::json!({"key": key, "command": null})]);
            let effective = effective_bindings_for_app(&descriptors, app, Some("[]"));
            assert!(!effective.iter().any(|binding| {
                binding.keystrokes == key && binding.action == "tab::NewTerminal"
            }));
        });
    }
}
