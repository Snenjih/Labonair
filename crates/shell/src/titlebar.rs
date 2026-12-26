// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Horizontal tab chrome and the global menu for the app window.
//!
//! The top layout places the tab strip and global menu in the draggable titlebar.
//! Bottom mode omits that row and places tabs plus menu above the statusbar; this
//! row stays interactive and never moves the window. Sidebar mode renders only
//! the global menu for the workspace to place in the sidebar footer or controls
//! corner (ADR 0002).

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, point, prelude::FluentBuilder, px, App, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Render, Styled, Window,
};
use labonair_command_palette::CommandSubmenu;
use labonair_settings::{Settings as _, SettingsStore, TabsChromeLayout, ThemeSettings};
use labonair_ui_kit::{icon_button_builder, popover_menu, ButtonSize, IconName, MenuItem, Palette};

use crate::theme::ThemeStore;
use crate::workspace::Workspace;

const HEADER_H: f32 = 40.0;

/// Navigation requested by the global menu. The titlebar
/// emits intent only; the shell composition root connects it to the owning
/// Settings, Workspace, and Command Palette surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TitlebarEvent {
    Settings,
    Keymap,
    Hosts,
    Palette(CommandSubmenu),
}

/// Window-space anchor for the global menu: the trigger bounds when known,
/// otherwise the click position before the first paint.
fn global_menu_anchor(
    trigger_bounds: Option<Bounds<Pixels>>,
    click: Point<Pixels>,
) -> Point<Pixels> {
    match trigger_bounds {
        Some(b) => b.bottom_left(),
        None => click,
    }
}
/// Left inset reserved for the macOS traffic-light buttons, plus extra
/// breathing room so the first tab doesn't crowd the traffic lights. Linux
/// has no traffic lights, so the tab strip starts flush there.
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_INSET: f32 = 100.0;
#[cfg(not(target_os = "macos"))]
const TRAFFIC_LIGHT_INSET: f32 = 8.0;

pub struct Titlebar {
    theme: Entity<ThemeStore>,
    workspace: Entity<Workspace>,
    /// The right-hand global menu dropdown.
    menu_open: bool,
    /// Window-space anchor for that dropdown — the bottom-left of the `⋯`
    /// trigger, so `popover_menu` drops below the button regardless of where
    /// inside it the click landed.
    menu_anchor: Point<Pixels>,
    /// The `⋯` trigger's window-space bounds from the last paint, measured by
    /// a `canvas` probe. Drives [`global_menu_anchor`].
    trigger_bounds: Option<Bounds<Pixels>>,
    /// Drag-to-move latch of [`crate::window_drag::region`].
    drag_latch: Rc<Cell<bool>>,
    focus_handle: FocusHandle,
}

impl Titlebar {
    pub fn new(
        theme: Entity<ThemeStore>,
        workspace: Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        if cx.has_global::<SettingsStore>() {
            cx.observe_global::<SettingsStore>(|_, cx| cx.notify())
                .detach();
        }
        Self {
            theme,
            workspace,
            menu_open: false,
            menu_anchor: point(px(0.0), px(HEADER_H)),
            trigger_bounds: None,
            drag_latch: Rc::default(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// The single right-hand icon button + its dropdown.
    ///
    /// The menu only publishes typed navigation intent. Feature behavior stays
    /// in the owning surface and is wired by `bootstrap`.
    fn render_account_menu(
        &mut self,
        probe: Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let open = self.menu_open;
        let anchor = self.menu_anchor;
        let view = cx.entity();

        // the dropdown is the shared `popover_menu` primitive (the
        // anchored sibling of `context_menu`) instead of a hand-rolled
        // absolutely-positioned card with its own hover styling.
        let menu = open.then(|| {
            let close = {
                let v = view.clone();
                move |cx: &mut App| {
                    v.update(cx, |this, cx| {
                        this.menu_open = false;
                        cx.notify();
                    })
                }
            };
            let items = vec![
                MenuItem::new("global-settings", "Settings\u{2026}")
                    .icon(IconName::Settings)
                    .keybind(["\u{2318}", ","])
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            emit_titlebar_event(&view, TitlebarEvent::Settings, cx);
                        }
                    }),
                MenuItem::new("global-keymap", "Keymap")
                    .icon(IconName::Pencil)
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            emit_titlebar_event(&view, TitlebarEvent::Keymap, cx);
                        }
                    }),
                MenuItem::separator(),
                MenuItem::new("global-themes", "Themes\u{2026}")
                    .icon(IconName::Sparkle)
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            emit_titlebar_event(
                                &view,
                                TitlebarEvent::Palette(CommandSubmenu::Themes),
                                cx,
                            );
                        }
                    }),
                MenuItem::new("global-icon-themes", "Icon Themes\u{2026}")
                    .icon(IconName::Palette)
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            emit_titlebar_event(
                                &view,
                                TitlebarEvent::Palette(CommandSubmenu::IconThemes),
                                cx,
                            );
                        }
                    }),
                MenuItem::new("global-hosts", "Hosts\u{2026}")
                    .icon(IconName::Server)
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            emit_titlebar_event(&view, TitlebarEvent::Hosts, cx);
                        }
                    }),
            ];
            let dismiss = move |_w: &mut Window, cx: &mut App| close(cx);
            (items, dismiss)
        });

        div()
            .relative()
            .flex_shrink_0()
            .child(
                icon_button_builder("account-menu", c, IconName::Ellipsis)
                    .size(ButtonSize::Icon)
                    .selected(open)
                    .tooltip("Menu")
                    .render()
                    .relative()
                    .child({
                        let weak = cx.weak_entity();
                        canvas(
                            move |bounds, _window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this.trigger_bounds != Some(bounds) {
                                        this.trigger_bounds = Some(bounds);
                                        cx.notify();
                                    }
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                            this.menu_open = !this.menu_open;
                            // Anchor the flyout's top-right under the button:
                            // snap-to-window pulls it left off this near-edge x.
                            this.menu_anchor = global_menu_anchor(this.trigger_bounds, ev.position);
                            cx.notify();
                        }),
                    ),
            )
            .children(menu.map(|(items, dismiss)| popover_menu(anchor, c, dismiss, items)))
            .children(probe)
    }
}

impl Titlebar {
    /// The strip as mounted in the top or bottom tab chrome: cached at its fixed
    /// size (ADR 0025).
    pub(crate) fn mounted(entity: Entity<Self>) -> gpui::AnyView {
        gpui::AnyView::from(entity).cached(
            gpui::StyleRefinement::default()
                .w_full()
                .h(px(HEADER_H))
                .flex_shrink_0(),
        )
    }
}

impl EventEmitter<TitlebarEvent> for Titlebar {}

fn emit_titlebar_event(view: &Entity<Titlebar>, event: TitlebarEvent, cx: &mut App) {
    view.update(cx, |this, cx| {
        this.menu_open = false;
        cx.emit(event);
        cx.notify();
    });
}

impl Titlebar {
    fn render_horizontal_bar(
        &mut self,
        at_top: bool,
        probe: Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (toolbar, border, floating) = {
            let theme = self.theme.read(cx);
            (
                theme.toolbar(),
                theme.border(),
                theme.metrics().pane_layout == labonair_theme::PaneLayout::Comfortable,
            )
        };
        let tabs = self.workspace.update(cx, |workspace, cx| {
            workspace.render_tab_bar(cx).into_any_element()
        });
        let bar = div()
            .id(if at_top { "titlebar" } else { "bottom-tabbar" })
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .h(px(HEADER_H))
            .w_full()
            .flex_shrink_0()
            .pl(px(if at_top { TRAFFIC_LIGHT_INSET } else { 8.0 }))
            .pr_2()
            .when(!floating, |bar| {
                bar.bg(toolbar).border_b_1().border_color(border)
            })
            .child(div().flex_1().min_w_0().child(tabs))
            .child(self.render_account_menu(None, cx))
            .children(probe);
        if at_top {
            crate::window_drag::region(bar, self.drag_latch.clone())
        } else {
            bar
        }
    }
}

impl Render for Titlebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "titlebar").entered();
        let probe = labonair_ui_kit::render_probe::enter("titlebar", cx);
        match ThemeSettings::try_get(cx)
            .map(|settings| settings.tabs_chrome_layout())
            .unwrap_or(TabsChromeLayout::Top)
        {
            TabsChromeLayout::Sidebar => self.render_account_menu(probe, cx).into_any_element(),
            TabsChromeLayout::Top => self
                .render_horizontal_bar(true, probe, cx)
                .into_any_element(),
            TabsChromeLayout::Bottom => self
                .render_horizontal_bar(false, probe, cx)
                .into_any_element(),
        }
    }
}

impl Focusable for Titlebar {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_menu_anchor_prefers_trigger_bottom_left() {
        // Known trigger bounds → any click inside produces the trigger's
        // bottom-left, so the menu is stable regardless of click x.
        let bounds = Bounds {
            origin: point(px(700.0), px(7.0)),
            size: gpui::size(px(26.0), px(26.0)),
        };
        let anchor = global_menu_anchor(Some(bounds), point(px(719.0), px(19.0)));
        assert_eq!(anchor, point(px(700.0), px(33.0)));
    }

    #[test]
    fn global_menu_anchor_falls_back_to_the_click_before_first_paint() {
        let anchor = global_menu_anchor(None, point(px(712.0), px(19.0)));
        assert_eq!(anchor, point(px(712.0), px(19.0)));
    }
}
