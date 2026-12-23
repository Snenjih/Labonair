// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal commands that change a terminal setting: `terminal::Toggle…` and
//! the font-size commands.

use std::rc::Rc;

use gpui::{App, Task};
use labonair_commands::Commands;
use labonair_commands_core::{
    CommandContext, CommandDescriptor, CommandError, CommandIcon, CommandId, CommandRegistryError,
    ResultSchema,
};
use labonair_settings::{bool_setting, BoolSetting, SettingsStore};
use serde_json::Value;

const TERMINAL: &[CommandContext] = &[CommandContext::Terminal, CommandContext::SshTerminal];

struct TerminalToggle {
    id: CommandId,
    title: &'static str,
    section: &'static str,
    contexts: &'static [CommandContext],
    icon: CommandIcon,
    setting: BoolSetting,
}

macro_rules! terminal_toggle {
    ($id:literal, $title:literal, $field:ident, $default:literal) => {
        TerminalToggle {
            id: CommandId::new($id),
            title: $title,
            section: "Terminal",
            contexts: TERMINAL,
            icon: CommandIcon::Check,
            setting: bool_setting!(terminal.$field, $default),
        }
    };
}

const TOGGLES: &[TerminalToggle] = &[
    terminal_toggle!(
        "terminal::ToggleCopyOnSelect",
        "Toggle: Copy on Select",
        terminal_copy_on_select,
        false
    ),
    terminal_toggle!(
        "terminal::ToggleRightClickPastes",
        "Toggle: Right-Click Pastes",
        terminal_right_click_pastes,
        false
    ),
    terminal_toggle!(
        "terminal::ToggleBell",
        "Toggle: Terminal Bell",
        terminal_bell,
        true
    ),
    terminal_toggle!(
        "terminal::ToggleConfirmClose",
        "Toggle: Confirm Closing Terminal Tabs",
        confirm_close_terminal_tab,
        true
    ),
    TerminalToggle {
        id: CommandId::new("terminal::ToggleCursorBlink"),
        title: "Toggle: Terminal Cursor Blink",
        section: "Settings",
        contexts: &[CommandContext::Terminal],
        icon: CommandIcon::Eye,
        setting: bool_setting!(terminal.terminal_cursor_blink, true),
    },
];

const DEFAULT_FONT_SIZE: u32 = 14;

/// How a font-size command changes `terminal_font_size`.
#[derive(Clone, Copy)]
enum FontSize {
    Step(i32),
    Reset,
}

struct FontCommand {
    id: CommandId,
    title: &'static str,
    bindings: &'static [&'static str],
    change: FontSize,
}

const FONT_COMMANDS: &[FontCommand] = &[
    FontCommand {
        id: CommandId::new("terminal::IncreaseFontSize"),
        title: "Increase Terminal Font Size",
        bindings: &["cmd-=", "cmd-+"],
        change: FontSize::Step(1),
    },
    FontCommand {
        id: CommandId::new("terminal::DecreaseFontSize"),
        title: "Decrease Terminal Font Size",
        bindings: &["cmd--"],
        change: FontSize::Step(-1),
    },
    FontCommand {
        id: CommandId::new("terminal::ResetFontSize"),
        title: "Reset Terminal Font Size",
        bindings: &["cmd-0"],
        change: FontSize::Reset,
    },
];

fn toggle_descriptor(toggle: &TerminalToggle) -> CommandDescriptor {
    CommandDescriptor::toggle(toggle.id, toggle.title, toggle.section)
        .with_contexts(toggle.contexts)
        .with_icon(toggle.icon)
}

fn font_descriptor(command: &FontCommand) -> CommandDescriptor {
    let mut descriptor = CommandDescriptor::new(command.id, command.title, "Terminal")
        .with_contexts(TERMINAL)
        .with_access(labonair_commands_core::Access::Change)
        .with_scope(labonair_commands_core::Scope::App)
        .with_result(ResultSchema::none());
    for binding in command.bindings {
        descriptor = descriptor
            .with_default_binding(*binding, Some(CommandContext::Terminal))
            .with_default_binding(*binding, Some(CommandContext::SshTerminal));
    }
    descriptor
}

fn set_font_size(change: FontSize, cx: &mut App) -> Result<Value, CommandError> {
    if !cx.has_global::<SettingsStore>() {
        return Err(CommandError::unavailable("settings are not loaded"));
    }
    cx.global_mut::<SettingsStore>()
        .update_user_settings(|content| {
            let current = content
                .terminal
                .terminal_font_size
                .unwrap_or(DEFAULT_FONT_SIZE);
            content.terminal.terminal_font_size = Some(match change {
                FontSize::Step(amount) => current.saturating_add_signed(amount).clamp(8, 48),
                FontSize::Reset => DEFAULT_FONT_SIZE,
            });
        })
        .map_err(CommandError::failed)?;
    Ok(Value::Null)
}

/// The descriptors [`register_commands`] registers.
pub fn command_descriptors() -> Vec<CommandDescriptor> {
    TOGGLES
        .iter()
        .map(toggle_descriptor)
        .chain(FONT_COMMANDS.iter().map(font_descriptor))
        .collect()
}

/// Registers the terminal setting toggles and font-size commands.
pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    for toggle in TOGGLES {
        commands.register_toggle(
            toggle_descriptor(toggle),
            Rc::new(|cx| toggle.setting.value(cx)),
            Rc::new(|cx| toggle.setting.flip(cx)),
        )?;
    }
    for command in FONT_COMMANDS {
        let change = command.change;
        commands.register(
            font_descriptor(command),
            Rc::new(move |_, cx| Task::ready(set_font_size(change, cx))),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandTarget};
    use labonair_settings::content::SettingsContent;

    use super::*;

    fn install_commands(cx: &mut TestAppContext) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "labonair-terminal-settings-commands-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join("settings.json");
        std::fs::write(&path, "{}\n").expect("create settings file");
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("register terminal settings commands");
        cx.update(|cx| {
            cx.set_global(SettingsStore::new(path));
            cx.set_global(commands);
        });
        directory
    }

    fn invoke(cx: &mut TestAppContext, id: CommandId) -> Result<Value, CommandError> {
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task = labonair_commands::dispatch(
                cx,
                id,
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
        receiver.try_recv().expect("command answered")
    }

    fn font_size(cx: &mut TestAppContext) -> Option<u32> {
        cx.update(|cx| {
            cx.global::<SettingsStore>()
                .merged()
                .terminal
                .terminal_font_size
        })
    }

    #[test]
    fn toggles_are_unique_and_round_trip_through_the_content_tree() {
        let mut ids = std::collections::HashSet::new();
        for toggle in TOGGLES {
            assert!(ids.insert(toggle.id), "{:?} listed twice", toggle.id);
            let mut content = SettingsContent::defaults();
            let before = (toggle.setting.get)(&content);
            (toggle.setting.set)(&mut content, !before);
            assert_eq!((toggle.setting.get)(&content), !before, "{:?}", toggle.id);
        }
    }

    #[gpui::test]
    fn every_terminal_toggle_command_flips_its_setting(cx: &mut TestAppContext) {
        let directory = install_commands(cx);
        for toggle in TOGGLES {
            let state = |cx: &mut TestAppContext| {
                cx.update(|cx| {
                    cx.global::<Commands>()
                        .toggle_state(toggle.id, cx)
                        .expect("toggle state is readable")
                })
            };
            let before = state(cx);
            assert_eq!(
                invoke(cx, toggle.id).expect("toggle command succeeds"),
                Value::Null,
                "{:?}",
                toggle.id
            );
            assert_ne!(before, state(cx), "{:?}", toggle.id);
        }
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }

    #[gpui::test]
    fn terminal_font_commands_change_the_font_size(cx: &mut TestAppContext) {
        let directory = install_commands(cx);

        invoke(cx, CommandId::new("terminal::IncreaseFontSize")).expect("increase succeeds");
        assert_eq!(font_size(cx), Some(15));

        invoke(cx, CommandId::new("terminal::DecreaseFontSize")).expect("decrease succeeds");
        assert_eq!(font_size(cx), Some(14));

        cx.update(|cx| {
            cx.global_mut::<SettingsStore>()
                .update_user_settings(|content| content.terminal.terminal_font_size = Some(30))
                .expect("font setting updates");
        });
        invoke(cx, CommandId::new("terminal::ResetFontSize")).expect("reset succeeds");
        assert_eq!(font_size(cx), Some(14));

        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }
}
