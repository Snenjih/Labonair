// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned statusbar controls for panel docks.

use gpui::{
    div, AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_panel::{DockPosition, PanelIcon, StatusItem, StatusSide};
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{icon_button_builder, ButtonSize, IconName, Palette};

use crate::Workspace;

pub(crate) fn panel_toggle_icon(icon: PanelIcon) -> IconName {
    match icon {
        PanelIcon::Explorer => IconName::FileTree,
        PanelIcon::SourceControl => IconName::GitBranch,
        PanelIcon::Snippets => IconName::BoltOutlined,
        PanelIcon::Ai => IconName::Chat,
        PanelIcon::Tabs => IconName::Tab,
    }
}

fn panel_toggle_command(persistent_name: &str) -> Option<labonair_commands_core::CommandId> {
    match persistent_name {
        "explorer" => Some(crate::command_ids::SIDEBAR_TOGGLE),
        _ => None,
    }
}

fn panel_toggle_title(persistent_name: &str) -> &'static str {
    match persistent_name {
        "explorer" => "Explorer",
        "source-control" => "Source Control",
        "snippets" => "Snippets",
        "tabs" => "Tabs",
        _ => "Panel",
    }
}

fn dock_buttons_id(position: DockPosition) -> &'static str {
    match position {
        DockPosition::Left => "dock-buttons-left",
        DockPosition::Right => "dock-buttons-right",
        DockPosition::Bottom => "dock-buttons-bottom",
    }
}

/// Panel buttons grouped by the dock edge they control.
pub struct DockPanelButtons {
    workspace: Entity<Workspace>,
    theme: Entity<ThemeStore>,
    position: DockPosition,
    dock_menu: Option<(SharedString, Point<Pixels>)>,
    hidden: std::collections::HashSet<SharedString>,
}

impl DockPanelButtons {
    pub fn new(
        workspace: Entity<Workspace>,
        theme: Entity<ThemeStore>,
        position: DockPosition,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<crate::status_placements::StatusBarLayoutTick>(|this, cx| {
            this.reload_hidden();
            cx.notify();
        })
        .detach();
        let mut this = Self {
            workspace,
            theme,
            position,
            dock_menu: None,
            hidden: Default::default(),
        };
        this.reload_hidden();
        this
    }

    fn reload_hidden(&mut self) {
        self.hidden = crate::status_placements::panel_toggle_visibility_load()
            .into_iter()
            .filter(|(_, value)| !value.as_bool().unwrap_or(true))
            .map(|(key, _)| SharedString::from(key))
            .collect();
    }

    fn open_dock_menu(
        &mut self,
        name: SharedString,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.dock_menu = Some((name, position));
        cx.notify();
    }

    fn render_dock_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use labonair_ui_kit::{context_menu, MenuItem};

        let (name, position) = self.dock_menu.clone()?;
        let current = self.position;
        let positions = {
            let workspace = self.workspace.read(cx);
            let mut positions = workspace
                .docks
                .dock(current)
                .move_destinations(name.as_ref(), cx);
            positions.push(current);
            positions.sort_by_key(|position| match position {
                DockPosition::Left => 0,
                DockPosition::Bottom => 1,
                DockPosition::Right => 2,
            });
            positions
        };
        let view = cx.entity();
        let close = {
            let view = view.clone();
            move |cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.dock_menu = None;
                    cx.notify();
                })
            }
        };
        let label = |position: DockPosition| match position {
            DockPosition::Left => "Dock Left",
            DockPosition::Right => "Dock Right",
            DockPosition::Bottom => "Dock Bottom",
        };

        let mut items = Vec::new();
        for destination in positions {
            let is_current = destination == current;
            let move_name = name.clone();
            let close = close.clone();
            items.push(
                MenuItem::new(
                    SharedString::from(format!("dock-move-{}", label(destination))),
                    label(destination),
                )
                .checked(is_current)
                .on_click(move |_, _, cx| {
                    if !is_current {
                        dispatch_panel_move(move_name.as_ref(), destination, cx);
                    }
                    close(cx);
                }),
            );
        }
        items.push(MenuItem::separator());
        let hide_name = name;
        let close_hide = close.clone();
        items.push(
            MenuItem::new("dock-hide", "Hide Button").on_click(move |_, _, cx| {
                dispatch_panel_toggle_visibility(hide_name.as_ref(), false, cx);
                close_hide(cx);
            }),
        );

        Some(context_menu(
            position,
            Palette::from_theme(self.theme.read(cx)),
            move |_window, cx| close(cx),
            items,
        ))
    }
}

impl Render for DockPanelButtons {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_status(window, cx)
    }
}

impl StatusItem for DockPanelButtons {
    fn id(&self) -> &'static str {
        dock_buttons_id(self.position)
    }

    fn default_side(&self) -> StatusSide {
        match self.position {
            DockPosition::Left => StatusSide::Left,
            DockPosition::Right | DockPosition::Bottom => StatusSide::Right,
        }
    }

    fn order(&self) -> i32 {
        match self.position {
            DockPosition::Left | DockPosition::Right => -10,
            DockPosition::Bottom => -20,
        }
    }

    fn group(&self) -> u32 {
        match self.position {
            DockPosition::Left => 0,
            DockPosition::Bottom => 8,
            DockPosition::Right => 9,
        }
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.workspace
            .read(cx)
            .docks
            .dock(self.position)
            .panels()
            .iter()
            .all(|panel| self.hidden.contains(panel.persistent_name()))
    }

    fn render_status(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::from_theme(self.theme.read(cx));
        let keybind_display = cx
            .try_global::<labonair_command_palette_core::KeybindDisplay>()
            .cloned()
            .unwrap_or_default();
        let mut panels = {
            let workspace = self.workspace.read(cx);
            let dock = workspace.docks.dock(self.position);
            let (open, active_name) = (dock.is_open(), dock.active_name());
            let icon_of = |name: &str| {
                workspace
                    .docks
                    .registry()
                    .iter()
                    .find(|registration| registration.persistent_name == name)
                    .map(|registration| registration.icon)
                    .unwrap_or(PanelIcon::Explorer)
            };
            dock.panels()
                .iter()
                .map(|panel| panel.persistent_name())
                .filter(|name| !self.hidden.contains(*name))
                .map(|name| {
                    (
                        SharedString::from(name),
                        panel_toggle_icon(icon_of(name)),
                        open && active_name == Some(name),
                    )
                })
                .collect::<Vec<_>>()
        };
        if self.position == DockPosition::Right {
            panels.reverse();
        }
        let dock_menu = self.render_dock_menu(cx);

        div()
            .relative()
            .flex()
            .items_center()
            .gap_0p5()
            .children(panels.into_iter().map(|(name, icon, active)| {
                let click_name = name.clone();
                let menu_name = name.clone();
                let title = panel_toggle_title(name.as_ref());
                let keys = panel_toggle_command(name.as_ref())
                    .map(|id| keybind_display.keys_for(id, None))
                    .unwrap_or_default();
                let tooltip = if keys.is_empty() {
                    SharedString::from(title)
                } else {
                    SharedString::from(format!("{title} ({})", keys.join("")))
                };
                icon_button_builder(
                    SharedString::from(format!("dock-btn-{name}")),
                    palette,
                    icon,
                )
                .size(ButtonSize::IconXxs)
                .icon_size(16.0)
                .selected(active)
                .tooltip(tooltip)
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    dispatch_panel_toggle(&this.workspace, click_name.as_ref(), cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                        this.open_dock_menu(menu_name.clone(), event.position, cx);
                    }),
                )
            }))
            .children(dock_menu)
            .into_any_element()
    }
}

fn dispatch_panel_toggle(workspace: &gpui::Entity<Workspace>, name: &str, cx: &mut App) {
    let workspace_state = workspace.read(cx);
    let dock = workspace_state
        .docks
        .dock(workspace_state.docks.dock_for_panel(name));
    let visible = !(dock.is_open() && dock.active_name() == Some(name));
    labonair_commands::dispatch_user(
        cx,
        crate::command_ids::SET_DOCK_VISIBLE,
        serde_json::json!({"dock": name, "visible": visible}),
    );
}

fn dispatch_panel_move(name: &str, position: DockPosition, cx: &mut App) {
    labonair_commands::dispatch_user(
        cx,
        crate::command_ids::MOVE_DOCK_PANEL,
        serde_json::json!({
            "dock": name,
            "position": crate::dock::position_slug(position),
        }),
    );
}

fn dispatch_panel_toggle_visibility(name: &str, visible: bool, cx: &mut App) {
    labonair_commands::dispatch_user(
        cx,
        crate::command_ids::SET_DOCK_TOGGLE_VISIBLE,
        serde_json::json!({"dock": name, "visible": visible}),
    );
}

/// Build a dock-panel status-bar contribution.
pub fn registration(
    workspace: &Entity<Workspace>,
    theme: &Entity<ThemeStore>,
    position: DockPosition,
    cx: &mut App,
) -> labonair_panel::StatusItemRegistration {
    let item = cx.new(|cx| DockPanelButtons::new(workspace.clone(), theme.clone(), position, cx));
    let handle = item.clone();
    labonair_panel::StatusItemRegistration {
        id: item.read(cx).id(),
        default_side: item.read(cx).default_side(),
        order: item.read(cx).order(),
        group: item.read(cx).group(),
        build: std::sync::Arc::new(move |_window, _cx| {
            std::sync::Arc::new(handle.clone()) as labonair_panel::AnyStatusItemHandle
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::TestAppContext;
    use labonair_panel::DockPosition;

    use crate::command_test_support::install;
    use crate::tabs_panel::{tabs_panel_registration, TabsPanel};
    use crate::test_fixture::Fixture;

    #[gpui::test]
    fn dock_toggle_dispatches_set_dock_visible(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let theme = cx.cx.update(|app| {
            app.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark))
        });
        let panel = cx
            .cx
            .update(|app| app.new(|cx| TabsPanel::new(fixture.workspace.clone(), theme, cx)));
        let registration = cx.cx.update(|app| tabs_panel_registration(&panel, app));
        let layout = serde_json::json!([{
            "position": "left",
            "open": false,
            "size": 260.0,
            "zoomed": false,
            "active_panel": "tabs",
            "panel_order": ["tabs"]
        }])
        .to_string();
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.docks.registry_mut().register(registration);
            workspace.docks.init(&layout, window, cx);
        });

        cx.cx
            .update(|app| dispatch_panel_toggle(&fixture.workspace, "tabs", app));
        fixture.wait(cx, "the dock visibility command", |workspace, _| {
            let dock = workspace.docks.dock(DockPosition::Left);
            dock.is_open() && dock.active_name() == Some("tabs")
        });
        cx.cx
            .update(|app| dispatch_panel_toggle(&fixture.workspace, "tabs", app));
        fixture.wait(cx, "the dock close command", |workspace, _| {
            !workspace.docks.dock(DockPosition::Left).is_open()
        });
    }

    #[gpui::test]
    fn dock_context_menu_move_dispatches_workspace_move_dock_panel(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let theme = cx.cx.update(|app| {
            app.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark))
        });
        let panel = cx
            .cx
            .update(|app| app.new(|cx| TabsPanel::new(fixture.workspace.clone(), theme, cx)));
        let registration = cx.cx.update(|app| tabs_panel_registration(&panel, app));
        let layout = serde_json::json!([{
            "position": "left",
            "open": false,
            "size": 260.0,
            "zoomed": false,
            "active_panel": "tabs",
            "panel_order": ["tabs"]
        }])
        .to_string();
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.docks.registry_mut().register(registration);
            workspace.docks.init(&layout, window, cx);
        });

        cx.cx
            .update(|app| dispatch_panel_move("tabs", DockPosition::Right, app));
        fixture.wait(cx, "the dock move command", |workspace, _| {
            workspace.docks.dock_of_panel("tabs") == Some(DockPosition::Right)
        });
    }

    #[gpui::test]
    fn dock_context_menu_hide_button_dispatches_workspace_set_dock_toggle_visible(
        cx: &mut TestAppContext,
    ) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let theme = cx.cx.update(|app| {
            app.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark))
        });
        let panel = cx
            .cx
            .update(|app| app.new(|cx| TabsPanel::new(fixture.workspace.clone(), theme, cx)));
        let registration = cx.cx.update(|app| tabs_panel_registration(&panel, app));
        let layout = serde_json::json!([{
            "position": "left",
            "open": false,
            "size": 260.0,
            "zoomed": false,
            "active_panel": "tabs",
            "panel_order": ["tabs"]
        }])
        .to_string();
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.docks.registry_mut().register(registration);
            workspace.docks.init(&layout, window, cx);
        });
        let previous_tick = cx.cx.read(|app| {
            app.try_global::<crate::status_placements::StatusBarLayoutTick>()
                .map_or(0, |tick| tick.0)
        });

        cx.cx
            .update(|app| dispatch_panel_toggle_visibility("tabs", false, app));
        fixture.wait(cx, "the dock toggle visibility command", |_, cx| {
            cx.try_global::<crate::status_placements::StatusBarLayoutTick>()
                .is_some_and(|tick| tick.0 > previous_tick)
        });
        let config = std::fs::read_to_string(
            fixture
                .dirs
                .config
                .join(labonair_settings_json::config_file::CONFIG_FILE),
        )
        .expect("read fixture config");
        let config: serde_json::Value =
            serde_json::from_str(&config).expect("parse fixture config");
        assert_eq!(config["panelToggleVisibility"]["tabs"], false);
    }
}
