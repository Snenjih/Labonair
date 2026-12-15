// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned command metadata.

use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandIcon, CommandId,
    PreviewRequest, ResultSchema, Scope,
};

use crate::command_ids;

pub const PREVIEW_APP: &str = "app";
pub const PREVIEW_ICON: &str = "icon";

fn set_action(command: CommandId, argument: &str, value: &str) -> SubmenuAction {
    SubmenuAction::Run {
        id: command,
        args: serde_json::json!({(argument): value}),
        target: labonair_commands_core::CommandTarget::default(),
    }
}

fn preview_reset() -> PreviewRequest {
    PreviewRequest {
        owner: "theme",
        kind: "reset",
        args: Vec::new(),
    }
}

fn preview_action(preview_kind: &'static str, id: &str) -> PreviewRequest {
    PreviewRequest {
        owner: "theme",
        kind: preview_kind,
        args: vec![id.to_string()],
    }
}

use crate::EditorThemeId;
use crate::{IconThemeRegistry, ThemePreference, ThemeRegistry};

/// Return the deterministic color-theme catalog owned by `labonair-theme`.
/// The family-level `default` entry follows the system light/dark mode.
pub fn app_theme_choices() -> Vec<(String, String)> {
    let mut choices = vec![("default".to_string(), "Labonair (System)".to_string())];
    choices.extend(
        ThemeRegistry::builtin()
            .list()
            .into_iter()
            .map(|meta| (meta.id(), meta.variant_name)),
    );
    choices
}

/// Return the deterministic icon-theme catalog owned by `labonair-theme`.
pub fn icon_theme_choices() -> Vec<(String, String)> {
    IconThemeRegistry::builtin()
        .list()
        .into_iter()
        .map(|meta| (meta.id, meta.name))
        .collect()
}

pub fn color_mode_submenu(active: ThemePreference) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("color-mode", "Color Mode", CommandSubmenu::ColorMode)
            .with_icon(CommandIcon::Refresh)
            .with_empty_hint("No color modes available"),
        items: [
            (ThemePreference::Dark, "dark", "Dark Mode"),
            (ThemePreference::Light, "light", "Light Mode"),
            (ThemePreference::System, "system", "System (Auto)"),
        ]
        .into_iter()
        .map(|(mode, id, title)| {
            SubmenuItem::new(
                id,
                title,
                set_action(CommandId::new("view::ChangeColorMode"), "mode", id),
            )
            .active(mode == active)
        })
        .collect(),
    }
}

pub fn editor_themes_submenu(
    rows: impl IntoIterator<Item = (EditorThemeId, bool)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "editor-themes",
            "Editor Themes",
            CommandSubmenu::EditorTheme,
        )
        .with_icon(CommandIcon::Sparkles)
        .with_empty_hint("No editor themes installed yet"),
        items: rows
            .into_iter()
            .map(|(id, active)| {
                SubmenuItem::new(
                    id.slug(),
                    theme_label(id.slug()),
                    set_action(CommandId::new("view::ChangeEditorTheme"), "slug", id.slug()),
                )
                .active(active)
            })
            .collect(),
    }
}

pub fn app_themes_submenu(
    rows: impl IntoIterator<Item = (String, String, bool)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("app-themes", "App Themes", CommandSubmenu::Themes)
            .with_icon(CommandIcon::Sparkles)
            .with_empty_hint("No themes installed yet")
            .with_preview_reset(preview_reset()),
        items: rows
            .into_iter()
            .map(|(id, title, active)| {
                SubmenuItem::new(
                    id.clone(),
                    title,
                    set_action(CommandId::new("view::ChangeAppTheme"), "id", &id),
                )
                .active(active)
                .with_preview(preview_action(PREVIEW_APP, &id))
            })
            .collect(),
    }
}

pub fn icon_themes_submenu(
    rows: impl IntoIterator<Item = (String, String, Option<String>, bool)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "icon-themes",
            "Icon Themes",
            CommandSubmenu::IconThemes,
        )
        .with_icon(CommandIcon::Palette)
        .with_empty_hint("No icon themes installed yet")
        .with_preview_reset(preview_reset()),
        items: rows
            .into_iter()
            .map(|(id, title, subtitle, active)| {
                SubmenuItem::new(
                    id.clone(),
                    title,
                    set_action(CommandId::new("view::ChangeIconTheme"), "id", &id),
                )
                .with_subtitle_opt(subtitle)
                .active(active)
                .with_preview(preview_action(PREVIEW_ICON, &id))
            })
            .collect(),
    }
}

fn theme_label(slug: &str) -> String {
    slug.split('-')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn change_app_theme_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("view::ChangeAppTheme"),
        "Change App Theme",
        "View",
    )
    .with_search_terms(&["appearance", "colors", "color scheme"])
    .with_icon(CommandIcon::Sparkles)
    .with_arg(ArgSpec::required(
        "id",
        ArgKind::String,
        "Registered app theme id",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn change_icon_theme_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("view::ChangeIconTheme"),
        "Change Icon Theme",
        "View",
    )
    .with_search_terms(&["icon set", "icons"])
    .with_icon(CommandIcon::Palette)
    .with_arg(ArgSpec::required(
        "id",
        ArgKind::String,
        "Registered icon theme id",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn change_color_mode_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("view::ChangeColorMode"),
        "Change Color Mode",
        "View",
    )
    .with_search_terms(&["light mode", "dark mode", "system theme"])
    .with_icon(CommandIcon::ChevronDown)
    .with_arg(
        ArgSpec::required("mode", ArgKind::String, "Color mode")
            .with_enum(&["system", "light", "dark"]),
    )
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn change_editor_theme_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("view::ChangeEditorTheme"),
        "Change Editor Theme",
        "View",
    )
    .with_icon(CommandIcon::Sparkles)
    .with_contexts(&[CommandContext::Editor])
    .with_arg(ArgSpec::required(
        "slug",
        ArgKind::String,
        "Registered editor theme slug",
    ))
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn install_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::INSTALL, "Install Theme", "Themes")
        .with_arg(ArgSpec::required(
            "id",
            ArgKind::String,
            "Registered theme family id",
        ))
        .with_arg(
            ArgSpec::optional(
                "mode",
                ArgKind::String,
                "Select this copy for light or dark mode",
            )
            .with_enum(&["light", "dark"]),
        )
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::object([("id", ResultSchema::string())]))
}

pub fn uninstall_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::UNINSTALL, "Uninstall Theme", "Themes")
        .with_arg(ArgSpec::required(
            "id",
            ArgKind::String,
            "Installed custom theme family id",
        ))
        .with_access(Access::Destructive)
        .with_scope(Scope::App)
        .confirms()
        .with_result(ResultSchema::none())
}

pub fn create_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::CREATE, "Create Theme", "Themes")
        .with_arg(ArgSpec::required(
            "name",
            ArgKind::String,
            "Theme family name",
        ))
        .with_arg(ArgSpec::required(
            "base",
            ArgKind::String,
            "Registered theme family id to copy",
        ))
        .with_arg(
            ArgSpec::optional(
                "mode",
                ArgKind::String,
                "Select the new family for light or dark mode",
            )
            .with_enum(&["light", "dark"]),
        )
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::object([("id", ResultSchema::string())]))
}

pub fn reload_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(command_ids::RELOAD, "Reload Themes", "Themes")
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        change_app_theme_descriptor(),
        change_icon_theme_descriptor(),
        change_color_mode_descriptor(),
        change_editor_theme_descriptor(),
        install_descriptor(),
        uninstall_descriptor(),
        create_descriptor(),
        reload_descriptor(),
    ]
}

#[cfg(test)]
mod tests {
    use super::{app_theme_choices, command_descriptors, icon_theme_choices};
    use labonair_commands_core::{Access, CommandContext, CommandId, Scope};

    #[test]
    fn app_theme_choices_are_static_and_include_embedded_variants() {
        let choices = app_theme_choices();
        assert_eq!(
            choices[0],
            ("default".to_string(), "Labonair (System)".to_string())
        );
        assert!(choices.iter().any(|(id, _)| id == "default/Labonair Light"));
        assert!(choices.iter().any(|(id, _)| id == "default/Labonair Dark"));
    }

    #[test]
    fn icon_theme_choices_are_static_and_builtin_only() {
        assert_eq!(
            icon_theme_choices(),
            vec![
                ("default".to_string(), "Labonair".to_string()),
                (
                    crate::MATERIAL_ICON_THEME_ID.to_string(),
                    "Material Icon Theme".to_string()
                )
            ]
        );
    }

    #[test]
    fn theme_commands_are_classified_and_require_palette_arguments() {
        let commands = command_descriptors();
        assert_eq!(commands.len(), 8);
        assert!(commands[..4].iter().all(|command| {
            command.access == Access::Change
                && command.scope == Scope::App
                && !command.appears_in_palette()
        }));
        assert_eq!(
            commands[..4]
                .iter()
                .map(|command| command.id)
                .collect::<Vec<_>>(),
            vec![
                CommandId::new("view::ChangeAppTheme"),
                CommandId::new("view::ChangeIconTheme"),
                CommandId::new("view::ChangeColorMode"),
                CommandId::new("view::ChangeEditorTheme"),
            ]
        );
        let editor_theme = commands
            .iter()
            .find(|command| command.id == CommandId::new("view::ChangeEditorTheme"))
            .expect("editor-theme command exists");
        assert_eq!(editor_theme.contexts, [CommandContext::Editor]);
        assert_eq!(commands[4].access, Access::Change);
        assert_eq!(commands[4].scope, Scope::App);
        assert_eq!(commands[5].access, Access::Destructive);
        assert!(commands[5].confirms);
        assert_eq!(
            commands[6].result,
            labonair_commands_core::ResultSchema::object([(
                "id",
                labonair_commands_core::ResultSchema::string()
            )])
        );
    }
}
