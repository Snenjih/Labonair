// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned application policy.
//!
//! `labonair-theme` owns the runtime `ThemeStore`, the deterministic built-in
//! catalogs, and the preview/activation *mechanics*. This sibling owns the
//! *policy* that connects those to the layered settings values: reading the
//! persisted preferences into the store, persisting a picker selection, and
//! the live hover-preview / cancel-revert used by the command palette.
//!
//! It was extracted from `labonair-settings-ui` so the Settings UI is a
//! values-only editor and does not own `ThemeStore` policy. `labonair-theme`
//! stays free of any `labonair-settings` dependency; the settings→theme
//! direction lives only here.

mod apply;
pub mod command_provider;
mod custom_themes;
pub(crate) mod settings_views;

pub use apply::{
    apply_window_blur, install_settings_bridge, theme_metrics_from_settings,
    typography_from_settings, window_background,
};
pub(crate) use apply::{preview_app_theme, set_mode_theme};
pub use settings_views::{ColorThemeSettings, IconThemeSettings};

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Entity, Global, Task, WeakEntity, Window, WindowId};
use labonair_theme::registry::RejectedTheme;
use labonair_theme::ThemeStore;

#[derive(Default)]
struct ThemeSettingsViews {
    by_window: std::collections::HashMap<WindowId, WeakEntity<ColorThemeSettings>>,
}

impl Global for ThemeSettingsViews {}

fn register_color_theme_view(window: &Window, view: &Entity<ColorThemeSettings>, cx: &mut App) {
    if !cx.has_global::<ThemeSettingsViews>() {
        cx.set_global(ThemeSettingsViews::default());
    }
    cx.global_mut::<ThemeSettingsViews>()
        .by_window
        .insert(window.window_handle().window_id(), view.downgrade());
}

pub(crate) fn color_theme_view(window: WindowId, cx: &App) -> Option<Entity<ColorThemeSettings>> {
    cx.try_global::<ThemeSettingsViews>()?
        .by_window
        .get(&window)?
        .upgrade()
}

/// Rescan the user themes folder and re-apply the persisted selection, so a
/// user family chosen in an earlier session becomes active once its file is
/// (re)loaded. Returns the files that were skipped (unreadable, malformed, or
/// missing a light or dark variant); the composition root reports each one
/// through the notification center.
pub fn reload_user_themes(
    theme: &Entity<ThemeStore>,
    dir: &Path,
    cx: &mut App,
) -> Vec<RejectedTheme> {
    let rejected = theme.update(cx, |store, cx| store.reload_user_themes(dir, cx));
    apply::apply_prefs_to_theme(theme, cx);
    rejected
}

pub(crate) fn reload_user_themes_async(
    theme: Entity<ThemeStore>,
    dir: PathBuf,
    cx: &mut App,
) -> Task<Result<Vec<RejectedTheme>, String>> {
    let load = cx.background_executor().spawn(async move {
        let mut registry = labonair_theme::ThemeRegistry::builtin();
        let rejected = registry.load_user_themes(&dir);
        (registry, rejected)
    });
    cx.spawn(async move |cx| {
        let (registry, rejected) = load.await;
        let reported = rejected.clone();
        cx.update(|cx| {
            theme.update(cx, |store, cx| {
                store.replace_user_themes(registry, rejected, cx)
            });
            apply::apply_prefs_to_theme(&theme, cx);
        })
        .map_err(|error| error.to_string())?;
        Ok(reported)
    })
}

/// Contribute the Theme-owned Settings surfaces. Both are inline: the colour
/// theme grid and the icon-theme picker render inside the Themes page.
/// `open_themes` is the fallback entry point (open Settings on the Themes
/// page) and `themes_dir` the user themes folder the grid offers to open.
pub fn register_settings_surfaces(
    registry: &mut labonair_settings::SettingsSurfaceRegistry,
    open_themes: impl Fn(&mut App) + Clone + 'static,
    themes_dir: PathBuf,
    open_file: impl Fn(PathBuf, &mut App) + Clone + 'static,
) -> Result<(), String> {
    use labonair_settings::{
        SettingsSurface, SettingsSurfaceContribution, SettingsSurfaceId, SettingsSurfacePage,
    };

    registry.register(SettingsSurfaceContribution::inline(
        SettingsSurface::new(
            SettingsSurfaceId::new("app-themes"),
            "Color theme",
            "Choose a color theme. Each theme provides a light and a dark variant.",
            "Choose theme…",
            SettingsSurfacePage::section("themes", "Themes", "Color theme"),
        ),
        open_themes.clone(),
        move |window, cx| {
            let theme = labonair_theme::theme_store(cx);
            let themes_dir = themes_dir.clone();
            let open_file = open_file.clone();
            let view = cx.new(|cx| ColorThemeSettings::new(theme, themes_dir, open_file, cx));
            register_color_theme_view(window, &view, cx);
            view.into()
        },
    ))?;
    registry.register(SettingsSurfaceContribution::inline(
        SettingsSurface::new(
            SettingsSurfaceId::new("icon-themes"),
            "Icon theme",
            "Choose the icon set used throughout the app.",
            "Choose icons…",
            SettingsSurfacePage::section("themes", "Themes", "Icon theme"),
        ),
        open_themes,
        |_window, cx| {
            let theme = labonair_theme::theme_store(cx);
            cx.new(|cx| IconThemeSettings::new(theme, cx)).into()
        },
    ))
}

#[cfg(test)]
mod settings_surface_tests {
    use super::*;

    #[test]
    fn theme_settings_surfaces_are_registered_by_their_owner() {
        let mut registry = labonair_settings::SettingsSurfaceRegistry::default();
        register_settings_surfaces(&mut registry, |_| {}, PathBuf::new(), |_, _| {}).unwrap();
        let surfaces = registry.surfaces();
        assert_eq!(surfaces.len(), 2);
        assert_eq!(
            surfaces[0].id,
            labonair_settings::SettingsSurfaceId::new("app-themes")
        );
        assert_eq!(
            surfaces[1].id,
            labonair_settings::SettingsSurfaceId::new("icon-themes")
        );
        assert!(surfaces.iter().all(|surface| surface.page.slug == "themes"));
    }
}
