// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `view::Toggle…` commands for the appearance settings the palette can flip.

use std::rc::Rc;

use gpui::App;
use labonair_commands::Commands;
use labonair_commands_core::{CommandDescriptor, CommandIcon, CommandId, CommandRegistryError};
use labonair_settings::content::appearance::Animations;
use labonair_settings::{bool_setting, BoolSetting};

struct ViewToggle {
    id: CommandId,
    title: &'static str,
    icon: CommandIcon,
    binding: Option<&'static str>,
    setting: BoolSetting,
}

macro_rules! view_toggle {
    ($id:literal, $title:literal, $field:ident, $default:literal) => {
        ViewToggle {
            id: CommandId::new($id),
            title: $title,
            icon: CommandIcon::Check,
            binding: None,
            setting: bool_setting!(appearance.$field, $default),
        }
    };
}

const TOGGLES: &[ViewToggle] = &[
    // Zen mode hides only the status bar (ADR 0002), so ON means the bar is hidden.
    ViewToggle {
        id: CommandId::new("view::ToggleZenMode"),
        title: "Toggle: Zen Mode (Hide Status Bar)",
        icon: CommandIcon::Eye,
        binding: Some("cmd-shift-z"),
        setting: BoolSetting {
            get: |c| !c.appearance.zen_mode_show_statusbar.unwrap_or(true),
            set: |c, zen| c.appearance.zen_mode_show_statusbar = Some(!zen),
        },
    },
    ViewToggle {
        id: CommandId::new("view::ToggleZenModeStatusbar"),
        title: "Toggle: Show Status Bar",
        icon: CommandIcon::Eye,
        binding: None,
        setting: bool_setting!(appearance.zen_mode_show_statusbar, true),
    },
    view_toggle!(
        "view::ToggleDimInactivePanes",
        "Toggle: Dim Inactive Panes",
        dim_inactive_panes,
        false
    ),
    view_toggle!(
        "view::TogglePaneHighlight",
        "Toggle: Pane Highlight",
        pane_highlight,
        false
    ),
    ViewToggle {
        id: CommandId::new("view::ToggleReduceMotion"),
        title: "Toggle: Reduce Motion",
        icon: CommandIcon::Check,
        binding: None,
        setting: BoolSetting {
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
    },
    view_toggle!(
        "view::ToggleTranslucentSurfaces",
        "Toggle: Translucent Surfaces",
        translucent_surfaces,
        false
    ),
];

fn descriptor(toggle: &ViewToggle) -> CommandDescriptor {
    let descriptor =
        CommandDescriptor::toggle(toggle.id, toggle.title, "View").with_icon(toggle.icon);
    match toggle.binding {
        Some(binding) => descriptor.with_default_binding(binding, None),
        None => descriptor,
    }
}

const RENDER_OVERLAY: CommandId = CommandId::new("view::ToggleRenderOverlay");

fn render_overlay_descriptor() -> CommandDescriptor {
    CommandDescriptor::toggle(RENDER_OVERLAY, "Toggle: Render Overlay", "View")
        .with_icon(CommandIcon::Eye)
}

fn toggle_render_overlay(cx: &mut App) {
    let enabled = labonair_ui_kit::render_probe::is_enabled(cx);
    labonair_ui_kit::render_probe::set_enabled(!enabled, cx);
}

/// The descriptors [`register_commands`] registers.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    TOGGLES
        .iter()
        .map(descriptor)
        .chain([render_overlay_descriptor()])
        .collect()
}

/// Registers the appearance toggles, each reporting its ON/OFF state.
pub(crate) fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    for toggle in TOGGLES {
        commands.register_toggle(
            descriptor(toggle),
            Rc::new(|cx| toggle.setting.value(cx)),
            Rc::new(|cx| toggle.setting.flip(cx)),
        )?;
    }
    commands.register_toggle(
        render_overlay_descriptor(),
        Rc::new(|cx| Some(labonair_ui_kit::render_probe::is_enabled(cx))),
        Rc::new(|cx| {
            toggle_render_overlay(cx);
            Ok(())
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use labonair_settings::content::SettingsContent;

    use super::*;

    fn toggle(id: &'static str) -> &'static ViewToggle {
        TOGGLES
            .iter()
            .find(|toggle| toggle.id == CommandId::new(id))
            .expect("toggle row")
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

    #[test]
    fn every_view_toggle_command_is_registered_with_its_id() {
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("view toggles register");
        for toggle in TOGGLES {
            assert!(commands.descriptor(toggle.id).is_some(), "{:?}", toggle.id);
        }
        assert_eq!(commands.descriptors().len(), TOGGLES.len() + 1);
    }

    #[gpui::test]
    fn render_overlay_command_flips_the_probe_without_touching_settings(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut commands = Commands::default();
        register_commands(&mut commands).expect("view toggles register");
        cx.update(|cx| {
            assert_eq!(commands.toggle_state(RENDER_OVERLAY, cx), Some(false));
            cx.set_global(commands);
        });
        for expected in [true, false] {
            cx.update(|cx| {
                toggle_render_overlay(cx);
                assert_eq!(
                    cx.global::<Commands>().toggle_state(RENDER_OVERLAY, cx),
                    Some(expected)
                );
            });
        }
    }

    #[test]
    fn zen_mode_is_on_exactly_when_the_status_bar_is_hidden() {
        let zen = toggle("view::ToggleZenMode");
        let bar = toggle("view::ToggleZenModeStatusbar");
        let mut content = SettingsContent::defaults();
        assert!((bar.setting.get)(&content));
        assert!(!(zen.setting.get)(&content));

        (zen.setting.set)(&mut content, true);
        assert_eq!(content.appearance.zen_mode_show_statusbar, Some(false));
        assert!(!(bar.setting.get)(&content));
    }

    #[test]
    fn zen_mode_keeps_its_default_binding() {
        let descriptor = descriptor(toggle("view::ToggleZenMode"));
        assert!(descriptor
            .default_bindings
            .iter()
            .any(|binding| binding.keystrokes == "cmd-shift-z"));
    }

    #[test]
    fn reduce_motion_toggle_writes_the_animations_level() {
        let reduce = toggle("view::ToggleReduceMotion");
        let mut content = SettingsContent::defaults();
        assert!(!(reduce.setting.get)(&content));

        (reduce.setting.set)(&mut content, true);
        assert_eq!(content.appearance.animations, Some(Animations::Off));
        assert!((reduce.setting.get)(&content));

        (reduce.setting.set)(&mut content, false);
        assert_eq!(content.appearance.animations, Some(Animations::Full));
    }
}
