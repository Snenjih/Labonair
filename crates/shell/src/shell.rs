// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-shell` — the thin composition layer.
//!
//! `AppShell` composes the titlebar, docks, workspace, statusbar and the
//! modal / overlay layer. It is the **only** crate that knows the concrete
//! panel types (it performs registration). No feature logic lives here — the
//! `app_shell.rs` holds the composition root.
//!
//! Modules kept here are shell-near: the native macOS menu bar (`menu`), the
//! window-geometry persistence (`window_state`), the bundled icon assets
//! (`assets`), plus the shell-near overlays / statusbar helpers
//! (`updater`). The dock model lives in `labonair-workspace` (`dock.rs`).

pub mod actions;
mod agent_skill;
pub mod app_shell;
pub mod assets;
#[cfg(unix)]
mod background_host_service;
pub mod bootstrap;
mod command_services;
pub mod commands;
pub mod composition;
mod control_loop;
mod explorer_service;
#[cfg(any(debug_assertions, feature = "gallery"))]
pub mod gallery;
pub mod keymap_loader;
pub mod menu;
pub mod modals;
mod onboarding;
mod palette_data;
mod path_install;
mod problems;
mod session_host;
mod settings_services;
mod shell_commands;
pub mod status_items;
mod theme_loader;
pub mod titlebar;
pub mod window_drag;
pub mod window_state;

pub use app_shell::AppShell;
pub use assets::Assets;
pub use composition::AppComposition;
#[cfg(any(debug_assertions, feature = "gallery"))]
pub use gallery::{open_gallery_window, Gallery};
pub use labonair_updater_ui::{RestartRequested, UpdaterStatus, UpdaterView};
pub use menu::init as init_menus;
pub use titlebar::Titlebar;

// --- Convenience re-exports for the `crates/app` bootstrap -----------------
// `main.rs` stays a straight-line bootstrap: it reaches every init hook
// through the single `labonair_shell::` import root. These simply forward to
// the crate that actually owns each hook (theme store, background store,
// notification center), so no bootstrap logic changed with the crate split.
pub use labonair_activity_ui::init as init_activity;
pub use labonair_background::init as init_background;
pub use labonair_notifications::init as init_notifications;
pub use labonair_settings::{init as init_settings, init_with_script as init_settings_with_script};
pub use labonair_theme::{init_fonts, init_theme};
pub use labonair_theme_ui::{apply_window_blur, window_background};

/// Routes script contributions and errors to the Settings, Keymap and
/// Notifications owners for the Scripting runtime.
pub struct ShellScriptSink;

impl labonair_scripting_ui::ScriptSink for ShellScriptSink {
    fn apply(
        &self,
        cx: &mut gpui::App,
        settings: labonair_settings::SettingsContent,
        source_lines: std::collections::BTreeMap<String, usize>,
        bindings: Vec<serde_json::Value>,
    ) {
        labonair_settings::apply_script_layer(cx, settings, source_lines);
        keymap_loader::update_script_keymap(cx, bindings);
    }

    fn notify_error(&self, cx: &mut gpui::App, path: &std::path::Path, message: String) {
        let path = path.display().to_string();
        let title = path
            .rsplit(std::path::MAIN_SEPARATOR)
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("init.lua")
            .to_owned();
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                labonair_notifications::Notification::problem_titled(
                    &crate::problems::OPERATION_FAILED,
                    title,
                    message,
                )
                .source("Scripting")
                .details(path)
                .action("workspace.open-script-error-file", "Open file")
                .dedupe_key("scripting.init-load-error"),
                cx,
            );
        });
    }

    fn watch(
        &self,
        cx: &gpui::App,
        config_dir: &std::path::Path,
        entry: &std::path::Path,
        on_change: std::rc::Rc<dyn Fn(&mut gpui::App)>,
    ) {
        let watched = |cx: &gpui::App, dir: std::path::PathBuf| {
            let on_change = on_change.clone();
            labonair_settings::watch_tree(cx, dir, vec!["lua".into(), "luau".into()], move |cx| {
                on_change(cx)
            });
        };
        watched(cx, config_dir.to_path_buf());
        if let Some(parent) = entry.parent() {
            if parent != config_dir && parent.is_dir() {
                watched(cx, parent.to_path_buf());
            }
        }
    }
}

/// Forward native deep-links from the app bootstrap to the owning feature.
pub fn handle_open_url(url: &str, cx: &mut gpui::App) -> bool {
    labonair_settings_ui::open_settings_deep_link(url, cx)
}

pub use labonair_updater::{UpdateManifest, CURRENT_VERSION};

// The `crate::…` paths used by `app_shell.rs` / `updater.rs` resolve through these.
pub(crate) mod background {
    pub(crate) use labonair_background::*;
}
pub(crate) mod updater {
    pub(crate) use labonair_updater_ui::*;
}
pub(crate) mod theme {
    pub(crate) use labonair_theme::store::*;
}
pub(crate) mod workspace {
    pub(crate) use labonair_workspace::{
        QuitKind, Workspace, WorkspaceEvent, WorkspaceRuntime, WorkspaceServices, WorkspaceShared,
    };
}
