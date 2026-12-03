// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Loads, merges, validates and live-reloads `keymap.json` (T19-008), and
//! feeds the result into [`crate::menu::apply_keymap`] plus the
//! `KeybindDisplay` GPUI global the command palette and panel-toggle
//! tooltips read to show effective bindings.
//!
//! The keymap module owns loading, merging, validation and recovery. This file
//! only adapts its immutable snapshot to GPUI bindings, display hints, and the
//! existing filesystem watcher.

use gpui::App;
use labonair_command_palette::KeybindDisplay;
use labonair_command_palette_runtime::RuntimeCommands;
use labonair_keymap::file::{self, EffectiveBinding, KeymapBlock, KeymapFile, ValidationIssue};
use serde_json::Value;

use crate::commands::CommandDispatcher;

#[derive(Clone, Default)]
struct ScriptKeymap(
    KeymapFile,
    std::collections::BTreeMap<(String, String), usize>,
);

impl gpui::Global for ScriptKeymap {}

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

/// The merged effective keymap: shipped defaults, then the user's
/// `keymap.json` (or the last known-good snapshot of it) on top.
pub(crate) fn effective_bindings_for_app(
    registry: &CommandDispatcher,
    cx: &App,
) -> Vec<EffectiveBinding> {
    let script = cx
        .try_global::<ScriptKeymap>()
        .map_or_else(KeymapFile::default, |script| script.0.clone());
    labonair_keymap::adapter::load_descriptors_with_script(registry.iter(), &script)
        .effective_bindings
}

/// Derive the command-keyed display snapshot used by all UI surfaces. The map
/// is context-agnostic by design: it picks the first effective binding for
/// each command.
fn display_map(effective: &[EffectiveBinding], registry: &CommandDispatcher) -> KeybindDisplay {
    let mut by_command = registry
        .iter()
        .map(|descriptor| (descriptor.id, None))
        .collect::<std::collections::HashMap<_, _>>();
    // A mode-only key is not a shortcut the palette or tooltips can promise.
    for binding in effective
        .iter()
        .filter(|binding| binding.mode.is_none() && binding.params.is_none())
    {
        if let Some(command) = labonair_keymap::runtime::command_for_action(&binding.action)
            .or_else(|| labonair_keymap::runtime::command_among(&binding.action, registry.iter()))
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
pub(crate) fn reload_and_apply(cx: &mut App, registry: &CommandDispatcher) {
    let registry = &registry.with_runtime(cx);
    let script_layer = cx.try_global::<ScriptKeymap>().cloned().unwrap_or_default();
    let script = script_layer.0.clone();
    for block in &script.0 {
        for (key, action) in &block.bindings {
            let Some(action) = action else { continue };
            if labonair_keymap::runtime::command_for_action(action)
                .or_else(|| labonair_keymap::runtime::command_among(action, registry.iter()))
                .is_none()
            {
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
    let snapshot = labonair_keymap::adapter::load_descriptors_with_script(registry.iter(), &script);
    let effective = snapshot.effective_bindings;
    crate::menu::apply_keymap(cx, &effective, registry);
    cx.set_global(display_map(&effective, registry));
}

/// Start the live fs-watch on `keymap.json` (T19-008 Anweisung #6) and reload
/// when runtime commands change. Call once at startup, after the first
/// [`reload_and_apply`].
pub(crate) fn watch(
    cx: &mut App,
    registry: CommandDispatcher,
    on_reload: impl Fn(&mut App) + Clone + 'static,
) {
    let runtime_registry = registry.clone();
    let runtime_on_reload = on_reload.clone();
    cx.observe_global::<RuntimeCommands>(move |cx| {
        reload_and_apply(cx, &runtime_registry);
        runtime_on_reload(cx);
    })
    .detach();
    let script_registry = registry.clone();
    let script_on_reload = on_reload.clone();
    cx.observe_global::<ScriptKeymap>(move |cx| {
        reload_and_apply(cx, &script_registry);
        script_on_reload(cx);
    })
    .detach();
    labonair_settings::watch_file(cx, file::user_keymap_path(), move |cx| {
        reload_and_apply(cx, &registry);
        on_reload(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette::canonical_action_name;

    /// `effective_bindings()` always includes the shipped default asset's
    /// bindings when no user `keymap.json` exists in this process's config
    /// dir (CI/test environments don't have one).
    #[test]
    fn effective_bindings_include_defaults() {
        let default = file::parse_keymap_jsonc(file::default_asset()).unwrap();
        let registry = crate::commands::register_builtin_commands();
        let effective =
            labonair_keymap::adapter::load_descriptors(registry.iter()).effective_bindings;
        let default_actions: std::collections::BTreeSet<&str> = default
            .0
            .iter()
            .flat_map(|b| b.bindings.iter())
            .filter_map(|(_, a)| a.as_deref())
            .filter_map(canonical_action_name)
            .collect();
        let effective_actions: std::collections::BTreeSet<&str> = effective
            .iter()
            .filter_map(|binding| canonical_action_name(&binding.action))
            .collect();
        for action in default_actions {
            assert!(
                effective_actions.contains(action),
                "default action {action} missing from effective bindings"
            );
        }
    }

    #[test]
    fn display_map_omits_unshifted_defaults() {
        let registry = crate::commands::register_builtin_commands();
        let effective =
            labonair_keymap::adapter::load_descriptors(registry.iter()).effective_bindings;
        let map = display_map(&effective, &registry);
        let expected_new_terminal = if cfg!(target_os = "macos") {
            "cmd-t"
        } else {
            "ctrl-t"
        };
        assert_eq!(
            map.by_command
                .get(&labonair_command_palette::CommandId::NewTerminalTab),
            Some(&Some(expected_new_terminal.to_string()))
        );
    }

    #[gpui::test]
    fn script_bindings_are_installed_as_the_highest_runtime_layer(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|_, app| {
            init_script_keymap(
                app,
                vec![serde_json::json!({
                    "key": "ctrl-alt-1",
                    "command": "tab::NewTerminal",
                    "args": {}
                })],
            );
            let registry = crate::commands::register_builtin_commands();
            let effective = effective_bindings_for_app(&registry, app);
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
            let key = if cfg!(target_os = "macos") {
                "cmd-t"
            } else {
                "ctrl-t"
            };
            init_script_keymap(app, vec![serde_json::json!({"key": key, "command": null})]);
            let registry = crate::commands::register_builtin_commands();
            let effective = effective_bindings_for_app(&registry, app);
            assert!(!effective.iter().any(|binding| {
                binding.keystrokes == key && binding.action == "tab::NewTerminal"
            }));
        });
    }
}
