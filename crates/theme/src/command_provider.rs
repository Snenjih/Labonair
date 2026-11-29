// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned command metadata.

use labonair_command_palette_core::{
    CommandContext, CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu,
    PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};

/// Palette action owner name of the theme capability.
pub const PALETTE_OWNER: &str = "themes";
pub const SET_COLOR_MODE: &str = "set-color-mode";
pub const SET_EDITOR_THEME: &str = "set-editor-theme";
pub const SET_APP_THEME: &str = "set-app-theme";
pub const SET_ICON_THEME: &str = "set-icon-theme";
/// Live preview. No args reverts every preview; `[kind, id]` previews one
/// theme where `kind` is [`PREVIEW_APP`] or [`PREVIEW_ICON`].
pub const PREVIEW: &str = "preview";
pub const PREVIEW_APP: &str = "app";
pub const PREVIEW_ICON: &str = "icon";

fn set_action(kind: &'static str, id: &str) -> SubmenuAction {
    SubmenuAction::Owner(PaletteAction::new(PALETTE_OWNER, kind).with_arg(id))
}

/// The "revert all previews" action shared by both theme pages.
fn preview_reset() -> PaletteAction {
    PaletteAction::new(PALETTE_OWNER, PREVIEW)
}

fn preview_action(preview_kind: &str, id: &str) -> PaletteAction {
    PaletteAction::new(PALETTE_OWNER, PREVIEW).with_args([preview_kind, id])
}

use crate::EditorThemeId;
use crate::{IconThemeRegistry, ThemePreference, ThemeRegistry};

#[derive(Clone, Copy, Debug, Default)]
pub struct ThemeCommandProvider;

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
            SubmenuItem::new(id, title, set_action(SET_COLOR_MODE, id)).active(mode == active)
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
                    set_action(SET_EDITOR_THEME, id.slug()),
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
                SubmenuItem::new(id.clone(), title, set_action(SET_APP_THEME, &id))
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
                SubmenuItem::new(id.clone(), title, set_action(SET_ICON_THEME, &id))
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

impl CommandProvider for ThemeCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(CommandId::ChangeAppTheme, "Change App Theme…", "View")
                .with_search_terms(&["appearance", "colors", "color scheme"])
                .with_icon(CommandIcon::Sparkles)
                .with_submenu(CommandSubmenu::Themes),
            CommandDescriptor::new(CommandId::ChangeIconTheme, "Change Icon Theme…", "View")
                .with_search_terms(&["icon set", "icons"])
                .with_icon(CommandIcon::Palette)
                .with_submenu(CommandSubmenu::IconThemes),
            CommandDescriptor::new(CommandId::ChangeColorMode, "Change Color Mode…", "View")
                .with_search_terms(&["light mode", "dark mode", "system theme"])
                .with_icon(CommandIcon::ChevronDown)
                .with_submenu(CommandSubmenu::ColorMode),
            CommandDescriptor::new(CommandId::ChangeEditorTheme, "Change Editor Theme…", "View")
                .with_contexts(&[CommandContext::Editor])
                .with_icon(CommandIcon::Sparkles)
                .with_submenu(CommandSubmenu::EditorTheme),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{app_theme_choices, icon_theme_choices};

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
}
