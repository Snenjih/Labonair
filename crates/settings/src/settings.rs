// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-settings` — the layered [`SettingsStore`].
//!
//! Loads every settings layer (`assets/settings/default.json` < the user's
//! `config.json` < …), merges them in the fixed order normative in
//! `docs/settings.md`, watches the user file live, and hands out
//! feature-local typed slices (`ThemeSettings::get(cx)`,
//! `TerminalSettings::get(cx)`, …) through the [`Settings`] trait. This is
//! the single settings surface every feature reads from.
//!
//! `extern crate self as labonair_settings` lets `#[derive(RegisterSetting)]`
//! (used by this crate's own `concrete.rs`) address this crate's root via the
//! same `::labonair_settings::*` absolute path a downstream crate would use,
//! without special-casing "am I the defining crate" in the macro.
extern crate self as labonair_settings;

mod appearance_accessors;
mod bool_setting;
mod concrete;
pub mod project;
mod registry;
pub mod schema;
mod settings_trait;
mod store;
pub mod surfaces;
mod tab_chrome;
mod watch;

pub use bool_setting::BoolSetting;
pub use concrete::{
    AgentActivityChannels, AgentActivityStatus, ConnectionsSettings, EditorSettings,
    ExplorerSettings, GeneralSettings, ScmSettings, SftpBrowserSettings, TerminalSettings,
    ThemeSettings, WorkspaceSettings,
};
pub use labonair_settings_content::file_manager::{
    ExplorerQuickAction, SftpColumn, SftpPaneLayout, SftpQuickAction,
};
pub use labonair_settings_content::workspace::{NotificationDelivery, ToastPosition};
pub use project::{ensure_project_settings_file, PROJECT_SETTINGS_WHITELIST};
pub use registry::{register_all, RegisteredSetting};
pub use schema::{description_for_path, json_schema, SettingsValidationError};
pub use settings_trait::Settings;
pub use store::{
    enqueue_user_settings_write, ensure_user_settings_file, flush_user_settings_writes,
    settings_schema_path, user_settings_path, SettingsLayer, SettingsStore, UserSettingsWrite,
    WorktreeId,
};
pub use surfaces::{
    InlineSurfaceBuilder, SettingsSurface, SettingsSurfaceContribution, SettingsSurfaceId,
    SettingsSurfaceMode, SettingsSurfacePage, SettingsSurfaceRegistry, FIRST_OWNER_PAGE_INDEX,
};
pub use tab_chrome::TabsChromeLayout;
pub use watch::{watch_dir, watch_file, watch_tree};

// Re-exported so `#[derive(RegisterSetting)]`'s generated code can address
// `gpui`/`inventory` through this crate's own path, whatever the consuming
// crate's own dependency list looks like.
pub use gpui;
pub use inventory;
pub use labonair_settings_content as content;
pub use labonair_settings_content::SettingsContent;
pub use labonair_settings_macros::RegisterSetting;

use gpui::App;

/// Build the store from `assets/settings/default.json` + the user's
/// `~/.config/labonair/config.json`, publish it as the
/// [`SettingsStore`] global, register every `#[derive(RegisterSetting)]`
/// type, and start the live fs-watch. Call once, before the first render
/// (`crates/app/src/main.rs`, right after `labonair_shell::init_fonts`).
pub fn init(cx: &mut App) {
    init_with_script(cx, SettingsContent::default(), Default::default());
}

/// Build settings and apply the runtime-only `Script` layer before registered
/// concrete settings are computed. Script data is never written to config.
pub fn init_with_script(
    cx: &mut App,
    script: SettingsContent,
    source_lines: std::collections::BTreeMap<String, usize>,
) {
    store::init(cx);
    apply_script_layer(cx, script, source_lines);
    register_all(cx);
    let user_path = cx.global::<SettingsStore>().user_path().to_path_buf();
    watch::spawn(cx, user_path);
    store::write_schema_file();
}

/// Atomically replace the runtime-only Script layer after a successful
/// transactional user-script reload. This layer is never persisted.
pub fn apply_script_layer(
    cx: &mut App,
    script: SettingsContent,
    source_lines: std::collections::BTreeMap<String, usize>,
) {
    cx.global_mut::<SettingsStore>()
        .set_script_layer(script, source_lines);
}

/// Reload the user settings layer without doing file I/O or parsing on the
/// GPUI foreground thread. The result is applied only if the watched user
/// path still matches the path captured when reload began.
pub fn reload_user_layer(cx: &App) -> gpui::Task<Result<(), String>> {
    let path = cx.global::<SettingsStore>().user_path().to_path_buf();
    cx.spawn(async move |cx| {
        let load_path = path.clone();
        let loaded = cx
            .background_executor()
            .spawn(async move { store::load_user_layer(&load_path) })
            .await;
        let applied = cx
            .update(|cx| {
                let store = cx.global_mut::<SettingsStore>();
                if store.user_path() != path {
                    return false;
                }
                store.apply_user_layer_load(loaded);
                true
            })
            .map_err(|error| error.to_string())?;
        if applied {
            Ok(())
        } else {
            Err("settings path changed while reloading".into())
        }
    })
}

/// Set (or clear, with `None`) the active project root. Loads
/// `<root>/.labonair/settings.json` (if present) as the
/// `SettingsLayer::Project` layer, through the whitelist filter
/// (`project::filter_and_parse`), and (re)starts that file's live fs-watch; a
/// no-op if `root` is already the active (canonicalized) root. This crate has
/// no notion of workspace identity — call this from `labonair-workspace` only
/// after an explicit project transition, never for terminal cwd changes.
pub fn set_active_project_root(cx: &mut App, root: Option<std::path::PathBuf>) {
    let changed = cx
        .global_mut::<SettingsStore>()
        .set_active_project_root(root);
    if !changed {
        return;
    }
    let store = cx.global::<SettingsStore>();
    let generation = store.project_watch_generation();
    if let Some(root) = store.project_root().map(std::path::Path::to_path_buf) {
        let dir = root.join(".labonair");
        // If `.labonair` doesn't exist yet, there's nothing to watch — the
        // create-scaffold command re-invokes this function afterward
        // (`Workspace`'s "open/create project settings" command sets the
        // root again once the directory exists), which then starts the
        // watch normally.
        if dir.is_dir() {
            watch::spawn_project(cx, dir, generation);
        }
    }
}

/// Force-reload the active project layer and (re)start its fs-watch, even
/// though the root itself hasn't changed. Call this right after
/// [`ensure_project_settings_file`] creates `<root>/.labonair/` for a root
/// that had no such directory yet, so there is something to watch;
/// otherwise `set_active_project_root` with the same root would stay a
/// no-op. No-op if no project root is currently active.
pub fn refresh_project_watch(cx: &mut App) {
    let Some(generation) = cx.global_mut::<SettingsStore>().rewatch_project() else {
        return;
    };
    let store = cx.global::<SettingsStore>();
    if let Some(root) = store.project_root().map(std::path::Path::to_path_buf) {
        let dir = root.join(".labonair");
        if dir.is_dir() {
            watch::spawn_project(cx, dir, generation);
        }
    }
}
