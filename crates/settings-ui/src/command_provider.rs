// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings-UI-owned commands: the settings window entry points and the
//! `settings::SetChoice` command behind the enumerated-setting pickers.

use std::rc::Rc;

use gpui::{App, Task};
use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandIcon, CommandId,
    CommandRegistryError, ResultSchema, Scope,
};
use labonair_settings::SettingsStore;
use serde_json::Value;

/// Command for changing one of the enumerated settings.
pub const SET_CHOICE: CommandId = CommandId::new("settings::SetChoice");

fn set_choice_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(SET_CHOICE, "Set Choice", "Settings")
        .with_arg(
            ArgSpec::required("setting", ArgKind::String, "Setting to change")
                .with_enum(&["uiDensity", "terminalCursorStyle"])
                .with_enum_error_prefix("unsupported setting"),
        )
        .with_arg(
            ArgSpec::required("value", ArgKind::String, "Value for the setting")
                .with_enum(&[
                    "compact",
                    "default",
                    "comfortable",
                    "block",
                    "bar",
                    "underline",
                ])
                .with_enum_error_prefix("invalid setting value"),
        )
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
        .without_palette_row()
}

fn set_choice_result(setting: &str, value: &str, cx: &mut App) -> Result<Value, CommandError> {
    use labonair_settings_content::terminal::CursorStyle;

    if !cx.has_global::<SettingsStore>() {
        return Err(CommandError::unavailable("settings are not loaded"));
    }
    let update = match setting {
        "uiDensity" => match value {
            "compact" | "default" | "comfortable" => cx
                .global_mut::<SettingsStore>()
                .update_user_settings(|content| {
                    content.appearance.ui_density = Some(value.to_owned());
                }),
            _ => {
                return Err(CommandError::bad_args(format!(
                    "invalid value `{value}` for setting `{setting}`"
                )));
            }
        },
        "terminalCursorStyle" => {
            let style = match value {
                "block" => CursorStyle::Block,
                "bar" => CursorStyle::Bar,
                "underline" => CursorStyle::Underline,
                _ => {
                    return Err(CommandError::bad_args(format!(
                        "invalid value `{value}` for setting `{setting}`"
                    )));
                }
            };
            cx.global_mut::<SettingsStore>()
                .update_user_settings(|content| {
                    content.terminal.terminal_cursor_style = Some(style);
                })
        }
        _ => {
            return Err(CommandError::bad_args(format!(
                "unsupported setting `{setting}`"
            )))
        }
    };
    update.map_err(CommandError::failed)?;
    Ok(Value::Null)
}

fn set_choice_handler() -> Handler {
    std::rc::Rc::new(|call, cx| {
        let setting = call.args.get("setting").and_then(Value::as_str);
        let value = call.args.get("value").and_then(Value::as_str);
        let result = match (setting, value) {
            (Some(setting), Some(value)) => set_choice_result(setting, value, cx),
            _ => Err(CommandError::bad_args("setting and value are required")),
        };
        Task::ready(result)
    })
}

/// Rows for the Settings-owned picker sub-pages. `current` is the active wire
/// value.
pub fn choice_submenu(
    submenu: CommandSubmenu,
    setting: &str,
    title: &str,
    current: &str,
) -> SubmenuSnapshot {
    let choices: &[(&str, &str)] = match setting {
        "uiDensity" => &[
            ("compact", "Compact"),
            ("default", "Default"),
            ("comfortable", "Comfortable"),
        ],
        "terminalCursorStyle" => &[
            ("block", "Block"),
            ("bar", "Bar"),
            ("underline", "Underline"),
        ],
        _ => &[],
    };
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(setting, title, submenu)
            .with_icon(if setting == "uiDensity" {
                CommandIcon::PanelTop
            } else {
                CommandIcon::Terminal
            })
            .with_empty_hint("No options available"),
        items: choices
            .iter()
            .map(|(value, label)| {
                SubmenuItem::new(
                    *value,
                    *label,
                    SubmenuAction::Run {
                        id: CommandId::new("settings::SetChoice"),
                        args: serde_json::json!({"setting": setting, "value": value}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                )
                .active(*value == current)
            })
            .collect(),
    }
}

/// `settings::Open`: the Settings window.
pub const OPEN: CommandId = CommandId::new("settings::Open");

pub fn open_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN, "Open Settings", "Application")
        .with_search_terms(&["preferences", "configuration", "options"])
        .with_icon(CommandIcon::Edit)
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

/// The descriptors [`register_commands`] registers.
pub fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![open_descriptor(), set_choice_descriptor()]
}

/// Register the settings window entry point and `settings::SetChoice`.
pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    let open: Handler = Rc::new(|_call, cx| {
        super::open_settings_window(None, cx);
        Task::ready(Ok(Value::Null))
    });
    commands.register(open_descriptor(), open)?;
    commands.register(set_choice_descriptor(), set_choice_handler())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandTarget};
    use serde_json::json;

    use super::*;

    fn install_commands(cx: &mut TestAppContext) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "labonair-settings-ui-commands-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join("settings.json");
        std::fs::write(&path, "{}\n").expect("create settings file");
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("register settings commands");
        cx.update(|cx| {
            cx.set_global(SettingsStore::new(path));
            cx.set_global(commands);
        });
        directory
    }

    fn invoke(cx: &mut TestAppContext, id: CommandId, args: Value) -> Result<Value, CommandError> {
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task =
                labonair_commands::dispatch(cx, id, args, Actor::User, CommandTarget::default());
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        receiver.try_recv().expect("command answered")
    }

    #[test]
    fn settings_commands_are_registered_with_their_ids() {
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("register settings commands");
        for id in [OPEN, SET_CHOICE] {
            assert!(commands.descriptor(id).is_some(), "{id}");
        }
        assert_eq!(commands.descriptors().len(), command_descriptors().len());
    }

    #[gpui::test]
    fn set_choice_sets_the_terminal_cursor_style(cx: &mut TestAppContext) {
        let directory = install_commands(cx);
        assert_eq!(
            invoke(
                cx,
                SET_CHOICE,
                json!({"setting": "terminalCursorStyle", "value": "underline"}),
            )
            .expect("cursor style is supported"),
            Value::Null
        );
        assert_eq!(
            cx.update(|cx| {
                cx.global::<SettingsStore>()
                    .merged()
                    .terminal
                    .terminal_cursor_style
            }),
            Some(labonair_settings_content::terminal::CursorStyle::Underline)
        );
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }

    #[gpui::test]
    fn set_choice_with_an_unlisted_setting_is_bad_args(cx: &mut TestAppContext) {
        let directory = install_commands(cx);
        let error = invoke(
            cx,
            SET_CHOICE,
            json!({"setting": "vimMode", "value": "true"}),
        )
        .expect_err("unlisted setting is rejected");
        assert_eq!(
            error.code,
            labonair_commands_core::CommandErrorCode::BadArgs
        );
        assert_eq!(error.message, "unsupported setting `vimMode`");
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }

    #[gpui::test]
    fn set_choice_with_an_invalid_value_is_bad_args(cx: &mut TestAppContext) {
        let directory = install_commands(cx);
        let error = invoke(
            cx,
            SET_CHOICE,
            json!({"setting": "terminalCursorStyle", "value": "comfortable"}),
        )
        .expect_err("value is invalid for this setting");
        assert_eq!(
            error.code,
            labonair_commands_core::CommandErrorCode::BadArgs
        );
        assert!(error.message.contains("invalid value"));
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }
}
