// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned palette action handling.
//!
//! `labonair-theme`'s `ThemeCommandProvider` contributes the command
//! descriptors and submenu snapshots; this handler applies the user's typed
//! selection (preview / activate / persist) through the [`crate::apply`]
//! policy. Moved out of `labonair-settings-ui` in R08-005.

use gpui::Entity;
use labonair_command_palette_runtime::PaletteActionHandlerRegistry;
use labonair_theme::command_provider::{
    PALETTE_OWNER, PREVIEW, PREVIEW_APP, PREVIEW_ICON, SET_APP_THEME, SET_COLOR_MODE,
    SET_EDITOR_THEME, SET_ICON_THEME,
};
use labonair_theme::{EditorThemeId, ThemeStore};

/// Register the runtime bridge for theme palette actions. `labonair-theme`
/// owns the static catalogs and `ThemeStore`; this owner applies and persists
/// the selection.
pub fn register_palette_action_handlers(
    registry: &mut PaletteActionHandlerRegistry,
    theme: &Entity<ThemeStore>,
) {
    let theme = theme.clone();
    registry
        .register(PALETTE_OWNER, move |action, _window, cx| {
            match action.kind() {
                PREVIEW => {
                    // No args reverts every preview; `[kind, id]` previews one
                    // theme and clears the other kind.
                    let (app, icon) = match (action.arg(0), action.arg(1)) {
                        (Some(PREVIEW_APP), Some(id)) => (Some(id), None),
                        (Some(PREVIEW_ICON), Some(id)) => (None, Some(id)),
                        _ => (None, None),
                    };
                    crate::preview_app_theme(app, &theme, cx);
                    let _ = theme.update(cx, |theme, cx| theme.preview_icon_theme(icon, cx));
                    true
                }
                SET_APP_THEME => match action.arg(0) {
                    Some(id) => {
                        crate::activate_app_theme(id, cx);
                        true
                    }
                    None => false,
                },
                SET_ICON_THEME => {
                    let Some(id) = action.arg(0) else {
                        return false;
                    };
                    if cx.has_global::<labonair_settings::SettingsStore>() {
                        let persisted_id = id.to_string();
                        let _ = cx
                            .global_mut::<labonair_settings::SettingsStore>()
                            .update_user_settings(move |c| {
                                c.appearance.icon_theme = Some(persisted_id);
                            });
                    }
                    let _ = theme.update(cx, |theme, cx| {
                        theme.set_active_icon_theme(id.to_string(), cx)
                    });
                    true
                }
                SET_COLOR_MODE => {
                    use labonair_settings::content::general::ThemePref;
                    let value = match action.arg(0) {
                        Some("system") => ThemePref::System,
                        Some("light") => ThemePref::Light,
                        Some("dark") => ThemePref::Dark,
                        _ => return false,
                    };
                    if cx.has_global::<labonair_settings::SettingsStore>() {
                        let _ = cx
                            .global_mut::<labonair_settings::SettingsStore>()
                            .update_user_settings(|c| c.general.theme = Some(value));
                    }
                    true
                }
                SET_EDITOR_THEME => {
                    let Some(editor_theme) = action.arg(0).and_then(EditorThemeId::from_slug)
                    else {
                        return false;
                    };
                    if cx.has_global::<labonair_settings::SettingsStore>() {
                        let editor_slug = editor_theme.slug().to_string();
                        let _ = cx
                            .global_mut::<labonair_settings::SettingsStore>()
                            .update_user_settings(move |c| {
                                c.editor.editor_theme = Some(editor_slug);
                            });
                    }
                    true
                }
                _ => false,
            }
        })
        .expect("theme palette action handler must have a unique owner");
}
