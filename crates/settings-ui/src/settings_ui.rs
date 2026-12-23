// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-settings-ui` — the settings OS window and its preferences store.
//!
//! The settings OS window and its UI. The UI is generated from the typed
//! `SettingsContent` tree (`labonair-settings-content`) via the layered
//! `SettingsStore` (`labonair-settings`); see `schema.rs` (the field registry) and
//! `pages.rs` (the declarative navigation model). Features read their typed slice of
//! the store through the `Settings` trait.

mod about;
mod apply;
mod background_host;
pub mod command_provider;
pub mod config_commands;
mod confirmation;
mod editor_preview;
mod pages;
mod panes;
mod previews;
mod problems;
mod schema;
mod search;
mod services;
mod terminal_preview;
mod view;
mod visibility;
mod window;

#[cfg(test)]
mod tests;

pub use confirmation::present_command_confirmation;
pub use services::{
    AboutService, BackgroundHostService, BackgroundHostSession, BackgroundHostSnapshot,
    BackgroundHostStatus, ServiceFuture, SettingsFileTarget, SettingsServices, SettingsSurface,
    SettingsSurfaceContribution, SettingsSurfaceId, SettingsSurfacePage, SettingsSurfaceRegistry,
    SystemFontService,
};
pub use view::SettingsView;
pub use window::{open_settings_deep_link, open_settings_window, set_settings_deps};
