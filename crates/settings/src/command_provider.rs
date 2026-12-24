// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings-owned command metadata.

use gpui::{App, Task};
use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, ResultSchema, Scope,
};
use serde_json::Value;

use crate::SettingsStore;
use labonair_settings_content::appearance::Animations;
use labonair_settings_content::editor::EditorModalMode;
use labonair_settings_content::SettingsContent;

/// One boolean setting exposed as a `Toggle: …` palette row. `get` reads the
/// merged value (defaults are always populated), `set` writes the user layer.
struct BoolToggle {
    id: CommandId,
    title: &'static str,
    section: &'static str,
    contexts: &'static [CommandContext],
    icon: CommandIcon,
    get: fn(&SettingsContent) -> bool,
    set: fn(&mut SettingsContent, bool),
}

macro_rules! bool_toggle {
    ($id:literal, $title:literal, $section:literal, $contexts:expr, $area:ident . $field:ident, $default:literal) => {
        BoolToggle {
            id: CommandId::new($id),
            title: $title,
            section: $section,
            contexts: $contexts,
            icon: CommandIcon::Check,
            get: |c| c.$area.$field.unwrap_or($default),
            set: |c, value| c.$area.$field = Some(value),
        }
    };
}

const EDITOR: &[CommandContext] = &[CommandContext::Editor];
const TERMINAL: &[CommandContext] = &[CommandContext::Terminal, CommandContext::SshTerminal];

/// The settings reachable from the palette without opening the Settings page.
/// One row per entry: add a setting here (plus its `CommandId`) and the
/// descriptor, handler and ON/OFF state follow.
const TOGGLES: &[BoolToggle] = &[
    BoolToggle {
        id: CommandId::new("view::ToggleZenMode"),
        title: "Toggle: Zen Mode",
        section: "Settings",
        contexts: &[],
        icon: CommandIcon::Eye,
        get: |c| c.appearance.zen_mode_show_statusbar.unwrap_or(true),
        set: |c, value| c.appearance.zen_mode_show_statusbar = Some(value),
    },
    BoolToggle {
        id: CommandId::new("view::ToggleZenModeStatusbar"),
        title: "Toggle: Show Status Bar",
        section: "Settings",
        contexts: &[],
        icon: CommandIcon::Eye,
        get: |c| c.appearance.zen_mode_show_statusbar.unwrap_or(true),
        set: |c, value| c.appearance.zen_mode_show_statusbar = Some(value),
    },
    bool_toggle!(
        "view::ToggleDimInactivePanes",
        "Toggle: Dim Inactive Panes",
        "View",
        &[],
        appearance.dim_inactive_panes,
        false
    ),
    bool_toggle!(
        "view::TogglePaneHighlight",
        "Toggle: Pane Highlight",
        "View",
        &[],
        appearance.pane_highlight,
        false
    ),
    BoolToggle {
        id: CommandId::new("view::ToggleReduceMotion"),
        title: "Toggle: Reduce Motion",
        section: "View",
        contexts: &[],
        icon: CommandIcon::Check,
        // On = reduced or no transitions; off = full transitions.
        get: |c| {
            matches!(
                c.appearance.animations,
                Some(Animations::Reduced | Animations::Off)
            )
        },
        set: |c, on| {
            c.appearance.animations = Some(if on {
                Animations::Off
            } else {
                Animations::Full
            });
        },
    },
    bool_toggle!(
        "view::ToggleTranslucentSurfaces",
        "Toggle: Translucent Surfaces",
        "View",
        &[],
        appearance.translucent_surfaces,
        false
    ),
    bool_toggle!(
        "editor::ToggleRelativeLineNumbers",
        "Toggle: Relative Line Numbers",
        "Editor",
        EDITOR,
        editor.editor_relative_line_numbers,
        false
    ),
    bool_toggle!(
        "editor::ToggleIndentGuides",
        "Toggle: Indentation Guides",
        "Editor",
        EDITOR,
        editor.editor_indentation_guides,
        true
    ),
    bool_toggle!(
        "editor::ToggleStickyContext",
        "Toggle: Sticky Scroll",
        "Editor",
        EDITOR,
        editor.editor_sticky_context,
        false
    ),
    bool_toggle!(
        "editor::ToggleBracketMatching",
        "Toggle: Bracket Matching",
        "Editor",
        EDITOR,
        editor.editor_bracket_matching,
        true
    ),
    bool_toggle!(
        "editor::ToggleGitGutter",
        "Toggle: Git Gutter",
        "Editor",
        EDITOR,
        editor.editor_git_gutter,
        true
    ),
    bool_toggle!(
        "editor::ToggleGitBlame",
        "Toggle: Git Blame",
        "Editor",
        EDITOR,
        editor.editor_git_blame_status,
        false
    ),
    bool_toggle!(
        "editor::ToggleDiagnostics",
        "Toggle: Diagnostics",
        "Editor",
        EDITOR,
        editor.editor_diagnostics,
        true
    ),
    bool_toggle!(
        "editor::ToggleErrorLens",
        "Toggle: Error Lens",
        "Editor",
        EDITOR,
        editor.editor_error_lens,
        false
    ),
    bool_toggle!(
        "editor::ToggleSemanticTokens",
        "Toggle: Semantic Highlighting",
        "Editor",
        EDITOR,
        editor.editor_semantic_tokens,
        true
    ),
    bool_toggle!(
        "editor::ToggleFormatOnSave",
        "Toggle: Format on Save",
        "Editor",
        EDITOR,
        editor.editor_format_on_save,
        false
    ),
    bool_toggle!(
        "editor::ToggleAutoSave",
        "Toggle: Auto Save",
        "Editor",
        EDITOR,
        editor.editor_auto_save,
        false
    ),
    bool_toggle!(
        "editor::ToggleTrimTrailingWhitespace",
        "Toggle: Trim Trailing Whitespace",
        "Editor",
        EDITOR,
        editor.editor_trim_trailing_whitespace,
        false
    ),
    bool_toggle!(
        "terminal::ToggleCopyOnSelect",
        "Toggle: Copy on Select",
        "Terminal",
        TERMINAL,
        terminal.terminal_copy_on_select,
        false
    ),
    bool_toggle!(
        "terminal::ToggleRightClickPastes",
        "Toggle: Right-Click Pastes",
        "Terminal",
        TERMINAL,
        terminal.terminal_right_click_pastes,
        false
    ),
    bool_toggle!(
        "terminal::ToggleBell",
        "Toggle: Terminal Bell",
        "Terminal",
        TERMINAL,
        terminal.terminal_bell,
        true
    ),
    bool_toggle!(
        "terminal::ToggleConfirmClose",
        "Toggle: Confirm Closing Terminal Tabs",
        "Terminal",
        TERMINAL,
        terminal.confirm_close_terminal_tab,
        true
    ),
    BoolToggle {
        id: CommandId::new("editor::ToggleWordWrap"),
        title: "Toggle: Editor Word Wrap",
        section: "Settings",
        contexts: EDITOR,
        icon: CommandIcon::ChevronDown,
        get: |c| c.editor.editor_word_wrap.unwrap_or(false),
        set: |c, value| c.editor.editor_word_wrap = Some(value),
    },
    BoolToggle {
        id: CommandId::new("editor::ToggleLineNumbers"),
        title: "Toggle: Line Numbers",
        section: "Settings",
        contexts: EDITOR,
        icon: CommandIcon::Check,
        get: |c| c.editor.editor_line_numbers.unwrap_or(true),
        set: |c, value| c.editor.editor_line_numbers = Some(value),
    },
    BoolToggle {
        id: CommandId::new("terminal::ToggleCursorBlink"),
        title: "Toggle: Terminal Cursor Blink",
        section: "Settings",
        contexts: &[CommandContext::Terminal],
        icon: CommandIcon::Eye,
        get: |c| c.terminal.terminal_cursor_blink.unwrap_or(true),
        set: |c, value| c.terminal.terminal_cursor_blink = Some(value),
    },
    BoolToggle {
        id: CommandId::new("editor::ToggleVimMode"),
        title: "Toggle: Vim Mode",
        section: "Settings",
        contexts: &[],
        icon: CommandIcon::Check,
        get: |c| {
            c.editor
                .editor_modal_mode
                .unwrap_or(EditorModalMode::Normal)
                == EditorModalMode::Vim
        },
        set: |c, value| {
            let current = c
                .editor
                .editor_modal_mode
                .unwrap_or(EditorModalMode::Normal);
            if value {
                c.editor.editor_modal_mode = Some(EditorModalMode::Vim);
            } else if current == EditorModalMode::Vim {
                c.editor.editor_modal_mode = Some(EditorModalMode::Normal);
            }
        },
    },
    BoolToggle {
        id: CommandId::new("editor::ToggleHelixMode"),
        title: "Toggle: Helix Mode",
        section: "Settings",
        contexts: &[],
        icon: CommandIcon::Check,
        get: |c| {
            c.editor
                .editor_modal_mode
                .unwrap_or(EditorModalMode::Normal)
                == EditorModalMode::Helix
        },
        set: |c, value| {
            let current = c
                .editor
                .editor_modal_mode
                .unwrap_or(EditorModalMode::Normal);
            if value {
                c.editor.editor_modal_mode = Some(EditorModalMode::Helix);
            } else if current == EditorModalMode::Helix {
                c.editor.editor_modal_mode = Some(EditorModalMode::Normal);
            }
        },
    },
    bool_toggle!(
        "view::ToggleRenderDiagnosticsOverlay",
        "Toggle: Render Diagnostics Overlay",
        "View",
        &[],
        workspace.render_diagnostics_overlay,
        false
    ),
    bool_toggle!(
        "view::ToggleRenderDiagnosticsFlash",
        "Toggle: Repaint Flash",
        "View",
        &[],
        workspace.render_diagnostics_flash,
        false
    ),
];

#[cfg(test)]
const FORMER_TOGGLE_IDS: [CommandId; 29] = [
    CommandId::new("view::ToggleZenMode"),
    CommandId::new("view::ToggleZenModeStatusbar"),
    CommandId::new("view::ToggleDimInactivePanes"),
    CommandId::new("view::TogglePaneHighlight"),
    CommandId::new("view::ToggleReduceMotion"),
    CommandId::new("view::ToggleTranslucentSurfaces"),
    CommandId::new("editor::ToggleRelativeLineNumbers"),
    CommandId::new("editor::ToggleIndentGuides"),
    CommandId::new("editor::ToggleStickyContext"),
    CommandId::new("editor::ToggleBracketMatching"),
    CommandId::new("editor::ToggleGitGutter"),
    CommandId::new("editor::ToggleGitBlame"),
    CommandId::new("editor::ToggleDiagnostics"),
    CommandId::new("editor::ToggleErrorLens"),
    CommandId::new("editor::ToggleSemanticTokens"),
    CommandId::new("editor::ToggleFormatOnSave"),
    CommandId::new("editor::ToggleAutoSave"),
    CommandId::new("editor::ToggleTrimTrailingWhitespace"),
    CommandId::new("terminal::ToggleCopyOnSelect"),
    CommandId::new("terminal::ToggleRightClickPastes"),
    CommandId::new("terminal::ToggleBell"),
    CommandId::new("terminal::ToggleConfirmClose"),
    CommandId::new("editor::ToggleWordWrap"),
    CommandId::new("editor::ToggleLineNumbers"),
    CommandId::new("terminal::ToggleCursorBlink"),
    CommandId::new("editor::ToggleVimMode"),
    CommandId::new("editor::ToggleHelixMode"),
    CommandId::new("view::ToggleRenderDiagnosticsOverlay"),
    CommandId::new("view::ToggleRenderDiagnosticsFlash"),
];

/// Current value of a table-driven toggle (`None` for any other command), so
/// the palette can show its ON/OFF state.
pub fn bool_toggle_state(id: CommandId, cx: &App) -> Option<bool> {
    let toggle = TOGGLES.iter().find(|toggle| toggle.id == id)?;
    let store = cx.try_global::<SettingsStore>()?;
    Some((toggle.get)(store.merged()))
}

fn toggle_descriptor(toggle: &BoolToggle) -> CommandDescriptor {
    let descriptor = CommandDescriptor::new(toggle.id, toggle.title, toggle.section)
        .with_contexts(toggle.contexts)
        .with_icon(toggle.icon)
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none());
    if toggle.id == CommandId::new("view::ToggleZenMode") {
        descriptor.with_default_binding("cmd-shift-z", None)
    } else {
        descriptor
    }
}

fn toggle_handler(toggle: &'static BoolToggle) -> Handler {
    std::rc::Rc::new(move |_, cx| {
        let Some(store) = cx.try_global::<SettingsStore>() else {
            return Task::ready(Err(CommandError::unavailable("settings are not loaded")));
        };
        let next = !(toggle.get)(store.merged());
        let result = cx
            .global_mut::<SettingsStore>()
            .update_user_settings(|content| (toggle.set)(content, next))
            .map(|()| Value::Null)
            .map_err(CommandError::failed);
        Task::ready(result)
    })
}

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

fn terminal_font_descriptor(id: CommandId, title: &str, bindings: &[&str]) -> CommandDescriptor {
    let mut descriptor = CommandDescriptor::new(id, title, "Terminal")
        .with_contexts(TERMINAL)
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none());
    for binding in bindings {
        descriptor = descriptor
            .with_default_binding(*binding, Some(CommandContext::Terminal))
            .with_default_binding(*binding, Some(CommandContext::SshTerminal));
    }
    descriptor
}

fn terminal_font_descriptors() -> [(CommandDescriptor, Option<i32>); 3] {
    [
        (
            terminal_font_descriptor(
                CommandId::new("terminal::IncreaseFontSize"),
                "Increase Terminal Font Size",
                &["cmd-=", "cmd-+"],
            ),
            Some(1),
        ),
        (
            terminal_font_descriptor(
                CommandId::new("terminal::DecreaseFontSize"),
                "Decrease Terminal Font Size",
                &["cmd--"],
            ),
            Some(-1),
        ),
        (
            terminal_font_descriptor(
                CommandId::new("terminal::ResetFontSize"),
                "Reset Terminal Font Size",
                &["cmd-0"],
            ),
            None,
        ),
    ]
}

fn set_terminal_font_size(delta: Option<i32>, cx: &mut App) -> Result<Value, CommandError> {
    const DEFAULT: u32 = 14;

    if !cx.has_global::<SettingsStore>() {
        return Err(CommandError::unavailable("settings are not loaded"));
    }
    cx.global_mut::<SettingsStore>()
        .update_user_settings(|content| {
            let current = content.terminal.terminal_font_size.unwrap_or(DEFAULT);
            content.terminal.terminal_font_size = Some(match delta {
                Some(amount) => current.saturating_add_signed(amount).clamp(8, 48),
                None => DEFAULT,
            });
        })
        .map_err(CommandError::failed)?;
    Ok(Value::Null)
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    TOGGLES
        .iter()
        .map(toggle_descriptor)
        .chain([set_choice_descriptor()])
        .chain(terminal_font_descriptors().map(|(descriptor, _)| descriptor))
        .collect()
}

pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    for toggle in TOGGLES {
        commands.register(toggle_descriptor(toggle), toggle_handler(toggle))?;
    }
    commands.register(set_choice_descriptor(), set_choice_handler())?;
    for (descriptor, delta) in terminal_font_descriptors() {
        commands.register(
            descriptor,
            std::rc::Rc::new(move |_, cx| Task::ready(set_terminal_font_size(delta, cx))),
        )?;
    }
    Ok(())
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
/// `settings::OpenProjectJson`: the project's `.labonair/settings.json`.
pub const OPEN_PROJECT_JSON: CommandId = CommandId::new("settings::OpenProjectJson");
/// `settings::OpenUserJson`: the user `settings.json`.
pub const OPEN_USER_JSON: CommandId = CommandId::new("settings::OpenUserJson");

pub fn open_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN, "Open Settings", "Application")
        .with_search_terms(&["preferences", "configuration", "options"])
        .with_icon(CommandIcon::Edit)
        .with_access(Access::Change)
        .with_scope(Scope::App)
}

pub fn open_project_json_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        OPEN_PROJECT_JSON,
        "Open Project Settings (.labonair/settings.json)",
        "Application",
    )
    .with_search_terms(&["project configuration", "workspace settings"])
    .with_icon(CommandIcon::Edit)
    .with_access(Access::Change)
    .with_scope(Scope::App)
}

pub fn open_user_json_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN_USER_JSON, "Open Settings (JSON)", "Application")
        .with_search_terms(&["settings file", "configuration file"])
        .with_icon(CommandIcon::Edit)
        .with_access(Access::Change)
        .with_scope(Scope::App)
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
            "labonair-settings-commands-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join(labonair_settings_json::config_file::CONFIG_FILE);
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

    fn remove_settings(directory: PathBuf) {
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }

    #[test]
    fn bool_toggles_are_unique_and_round_trip_through_the_content_tree() {
        let mut ids = std::collections::HashSet::new();
        for toggle in TOGGLES {
            assert!(ids.insert(toggle.id), "{:?} listed twice", toggle.id);
            let mut content = SettingsContent::defaults();
            let before = (toggle.get)(&content);
            (toggle.set)(&mut content, !before);
            assert_eq!((toggle.get)(&content), !before, "{:?}", toggle.id);
        }
    }

    #[test]
    fn every_toggle_has_a_command_descriptor() {
        let descriptors = command_descriptors();
        for toggle in TOGGLES {
            assert!(
                descriptors.iter().any(|d| d.id == toggle.id),
                "{:?}",
                toggle.id
            );
        }
    }

    #[test]
    fn former_toggle_id_list_matches_the_unified_table() {
        assert_eq!(FORMER_TOGGLE_IDS.len(), TOGGLES.len());
        for id in FORMER_TOGGLE_IDS {
            assert!(TOGGLES.iter().any(|toggle| toggle.id == id), "{id}");
        }
    }

    #[gpui::test]
    fn every_former_toggle_command_flips_its_setting(cx: &mut TestAppContext) {
        let directory = install_commands(cx);
        for id in FORMER_TOGGLE_IDS {
            let before = cx.update(|cx| bool_toggle_state(id, cx).expect("toggle setting loaded"));
            assert_eq!(
                invoke(cx, id, Value::Null).expect("toggle command succeeds"),
                Value::Null,
                "{id}"
            );
            let after = cx.update(|cx| bool_toggle_state(id, cx).expect("toggle setting loaded"));
            assert_ne!(before, after, "{id}");
        }
        remove_settings(directory);
    }

    #[gpui::test]
    fn terminal_font_commands_change_the_font_size(cx: &mut TestAppContext) {
        let directory = install_commands(cx);

        assert_eq!(
            invoke(
                cx,
                CommandId::new("terminal::IncreaseFontSize"),
                Value::Null
            )
            .expect("font increase succeeds"),
            Value::Null
        );
        assert_eq!(
            cx.update(|cx| cx
                .global::<SettingsStore>()
                .merged()
                .terminal
                .terminal_font_size),
            Some(15)
        );

        assert_eq!(
            invoke(
                cx,
                CommandId::new("terminal::DecreaseFontSize"),
                Value::Null
            )
            .expect("font decrease succeeds"),
            Value::Null
        );
        assert_eq!(
            cx.update(|cx| cx
                .global::<SettingsStore>()
                .merged()
                .terminal
                .terminal_font_size),
            Some(14)
        );

        cx.update(|cx| {
            cx.global_mut::<SettingsStore>()
                .update_user_settings(|content| content.terminal.terminal_font_size = Some(30))
                .expect("font setting updates");
        });
        assert_eq!(
            invoke(cx, CommandId::new("terminal::ResetFontSize"), Value::Null)
                .expect("font reset succeeds"),
            Value::Null
        );
        assert_eq!(
            cx.update(|cx| cx
                .global::<SettingsStore>()
                .merged()
                .terminal
                .terminal_font_size),
            Some(14)
        );

        remove_settings(directory);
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
        remove_settings(directory);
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
        remove_settings(directory);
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
        remove_settings(directory);
    }

    #[test]
    fn reduce_motion_toggle_writes_the_animations_level() {
        let toggle = TOGGLES
            .iter()
            .find(|toggle| toggle.id == CommandId::new("view::ToggleReduceMotion"))
            .expect("reduce motion row");
        let mut content = SettingsContent::defaults();
        assert!(!(toggle.get)(&content));

        (toggle.set)(&mut content, true);
        assert_eq!(content.appearance.animations, Some(Animations::Off));
        assert!((toggle.get)(&content));

        (toggle.set)(&mut content, false);
        assert_eq!(content.appearance.animations, Some(Animations::Full));
        assert!(!(toggle.get)(&content));
    }
}
