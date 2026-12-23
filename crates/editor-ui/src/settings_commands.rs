// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `editor::Toggle…` commands for the editor settings the palette can flip.

use std::rc::Rc;

use labonair_commands::Commands;
use labonair_commands_core::{CommandContext, CommandDescriptor, CommandId, CommandRegistryError};
use labonair_settings::content::editor::EditorModalMode;
use labonair_settings::{bool_setting, BoolSetting};

struct EditorToggle {
    id: CommandId,
    title: &'static str,
    section: &'static str,
    contexts: &'static [CommandContext],
    setting: BoolSetting,
}

const EDITOR: &[CommandContext] = &[CommandContext::Editor];

macro_rules! editor_toggle {
    ($id:literal, $title:literal, $field:ident, $default:literal) => {
        EditorToggle {
            id: CommandId::new($id),
            title: $title,
            section: "Editor",
            contexts: EDITOR,
            setting: bool_setting!(editor.$field, $default),
        }
    };
}

macro_rules! modal_mode_toggle {
    ($id:literal, $title:literal, $mode:ident) => {
        EditorToggle {
            id: CommandId::new($id),
            title: $title,
            section: "Settings",
            contexts: &[],
            setting: BoolSetting {
                get: |c| {
                    c.editor
                        .editor_modal_mode
                        .unwrap_or(EditorModalMode::Normal)
                        == EditorModalMode::$mode
                },
                set: |c, on| {
                    let current = c
                        .editor
                        .editor_modal_mode
                        .unwrap_or(EditorModalMode::Normal);
                    if on {
                        c.editor.editor_modal_mode = Some(EditorModalMode::$mode);
                    } else if current == EditorModalMode::$mode {
                        c.editor.editor_modal_mode = Some(EditorModalMode::Normal);
                    }
                },
            },
        }
    };
}

const TOGGLES: &[EditorToggle] = &[
    editor_toggle!(
        "editor::ToggleRelativeLineNumbers",
        "Toggle: Relative Line Numbers",
        editor_relative_line_numbers,
        false
    ),
    editor_toggle!(
        "editor::ToggleIndentGuides",
        "Toggle: Indentation Guides",
        editor_indentation_guides,
        true
    ),
    editor_toggle!(
        "editor::ToggleStickyContext",
        "Toggle: Sticky Scroll",
        editor_sticky_context,
        false
    ),
    editor_toggle!(
        "editor::ToggleBracketMatching",
        "Toggle: Bracket Matching",
        editor_bracket_matching,
        true
    ),
    editor_toggle!(
        "editor::ToggleGitGutter",
        "Toggle: Git Gutter",
        editor_git_gutter,
        true
    ),
    editor_toggle!(
        "editor::ToggleGitBlame",
        "Toggle: Git Blame",
        editor_git_blame_status,
        false
    ),
    editor_toggle!(
        "editor::ToggleDiagnostics",
        "Toggle: Diagnostics",
        editor_diagnostics,
        true
    ),
    editor_toggle!(
        "editor::ToggleErrorLens",
        "Toggle: Error Lens",
        editor_error_lens,
        false
    ),
    editor_toggle!(
        "editor::ToggleSemanticTokens",
        "Toggle: Semantic Highlighting",
        editor_semantic_tokens,
        true
    ),
    editor_toggle!(
        "editor::ToggleFormatOnSave",
        "Toggle: Format on Save",
        editor_format_on_save,
        false
    ),
    editor_toggle!(
        "editor::ToggleAutoSave",
        "Toggle: Auto Save",
        editor_auto_save,
        false
    ),
    editor_toggle!(
        "editor::ToggleTrimTrailingWhitespace",
        "Toggle: Trim Trailing Whitespace",
        editor_trim_trailing_whitespace,
        false
    ),
    editor_toggle!(
        "editor::ToggleWordWrap",
        "Toggle: Editor Word Wrap",
        editor_word_wrap,
        false
    ),
    editor_toggle!(
        "editor::ToggleLineNumbers",
        "Toggle: Line Numbers",
        editor_line_numbers,
        true
    ),
    modal_mode_toggle!("editor::ToggleVimMode", "Toggle: Vim Mode", Vim),
    modal_mode_toggle!("editor::ToggleHelixMode", "Toggle: Helix Mode", Helix),
];

fn descriptor(toggle: &EditorToggle) -> CommandDescriptor {
    CommandDescriptor::toggle(toggle.id, toggle.title, toggle.section)
        .with_contexts(toggle.contexts)
}

/// The descriptors [`register_commands`] registers.
pub fn command_descriptors() -> Vec<CommandDescriptor> {
    TOGGLES.iter().map(descriptor).collect()
}

/// Registers the editor setting toggles, each reporting its ON/OFF state.
pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    for toggle in TOGGLES {
        commands.register_toggle(
            descriptor(toggle),
            Rc::new(|cx| toggle.setting.value(cx)),
            Rc::new(|cx| toggle.setting.flip(cx)),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use labonair_settings::content::SettingsContent;

    use super::*;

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

    #[test]
    fn every_editor_toggle_command_is_registered_with_its_id() {
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("editor toggles register");
        for toggle in TOGGLES {
            assert!(commands.descriptor(toggle.id).is_some(), "{:?}", toggle.id);
        }
        assert_eq!(commands.descriptors().len(), 16);
    }

    #[test]
    fn modal_mode_toggles_leave_the_other_mode_alone() {
        let helix = TOGGLES
            .iter()
            .find(|toggle| toggle.id == CommandId::new("editor::ToggleHelixMode"))
            .expect("helix row");
        let mut content = SettingsContent::defaults();
        content.editor.editor_modal_mode = Some(EditorModalMode::Vim);
        (helix.setting.set)(&mut content, false);
        assert_eq!(content.editor.editor_modal_mode, Some(EditorModalMode::Vim));
    }
}
