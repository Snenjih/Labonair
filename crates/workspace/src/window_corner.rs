// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Window chrome without a top tabbar (`tabsLocation == "sidebar"` or
//! `tabBarPosition == "bottom"`, ADR 0002).
//!
//! The OS window controls float over one top corner. Exactly one surface owns
//! that corner (the side dock on that edge, else the pane area) and insets
//! itself; the inset doubles as a window drag region. In sidebar mode, while
//! the Tabs panel is not on screen, it also carries "Show Tabs Sidebar" and the
//! global menu, so those actions do not depend on the statusbar.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyView, Context, Div, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_panel::DockPosition;
use labonair_settings::Settings as _;
use labonair_settings::TabsChromeLayout;
use labonair_ui_kit::{icon_button_builder, ButtonSize, Density, IconName, Palette};

use crate::pane::{PaneId, SplitAxis};
use crate::pane_group::Member;
use crate::Workspace;

/// Height of a corner strip; matches the titlebar the window controls are
/// centred in.
const STRIP_HEIGHT: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlsSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerOwner {
    LeftDock,
    RightDock,
    /// The pane area (or the empty surface) between the side docks.
    Center,
}

/// Which top corner the window controls occupy, and which surface sits there.
/// The bottom dock never reaches the top.
pub fn window_corner(
    platform: Platform,
    left_open: bool,
    right_open: bool,
) -> (ControlsSide, CornerOwner) {
    match platform {
        Platform::MacOs if left_open => (ControlsSide::Left, CornerOwner::LeftDock),
        Platform::MacOs => (ControlsSide::Left, CornerOwner::Center),
        Platform::Windows | Platform::Linux if right_open => {
            (ControlsSide::Right, CornerOwner::RightDock)
        }
        Platform::Windows | Platform::Linux => (ControlsSide::Right, CornerOwner::Center),
    }
}

/// Horizontal space the window controls cover. macOS hides the traffic lights
/// in full screen.
fn controls_width(platform: Platform, fullscreen: bool) -> f32 {
    match platform {
        _ if fullscreen => 0.0,
        // Traffic lights at x = 19, 52px wide, plus breathing room.
        Platform::MacOs => 84.0,
        // Three 46px caption buttons.
        Platform::Windows | Platform::Linux => 138.0,
    }
}

/// The pane touching the top-left / top-right corner of a pane tree.
pub(crate) fn corner_pane(node: &Member, side: ControlsSide) -> Option<PaneId> {
    match node {
        Member::Pane(id) => Some(*id),
        Member::Axis(axis) => {
            let member = match (axis.axis, side) {
                (SplitAxis::Horizontal, ControlsSide::Right) => axis.members.last(),
                _ => axis.members.first(),
            };
            member.and_then(|member| corner_pane(member, side))
        }
    }
}

/// Whether `pane` has no pane above it in the tree rooted at `node`.
pub(crate) fn touches_top(node: &Member, pane: PaneId) -> bool {
    match node {
        Member::Pane(id) => *id == pane,
        Member::Axis(axis) => match axis.axis {
            SplitAxis::Horizontal => axis.members.iter().any(|m| touches_top(m, pane)),
            SplitAxis::Vertical => axis.members.first().is_some_and(|m| touches_top(m, pane)),
        },
    }
}

/// Turns an element into a window-move handle.
pub type DragRegion = Rc<dyn Fn(Stateful<Div>) -> Stateful<Div>>;

/// Window chrome the composition root lends to the workspace: the platform
/// drag handlers and the global menu button.
#[derive(Clone)]
pub struct WindowChrome {
    pub menu: AnyView,
    pub drag_region: DragRegion,
}

/// The window frame: the lent chrome and this frame's corner inset.
#[derive(Default)]
pub(crate) struct WindowFrame {
    /// Global menu and window-drag behavior lent by the composition root for
    /// no-titlebar layouts (ADR 0002).
    pub(crate) chrome: Option<WindowChrome>,
    /// This frame's window-controls inset; `None` while the titlebar is shown.
    pub(crate) corner: Option<CornerInset>,
}

/// The corner inset of the current frame.
#[derive(Clone, Copy)]
pub(crate) struct CornerInset {
    pub(crate) side: ControlsSide,
    pub(crate) owner: CornerOwner,
    controls: f32,
    /// The Tabs panel is off screen, so the inset carries its buttons.
    rescue: bool,
}

impl Workspace {
    pub fn set_window_chrome(&mut self, chrome: WindowChrome) {
        self.frame.chrome = Some(chrome);
    }

    pub(crate) fn tabs_in_sidebar(cx: &gpui::App) -> bool {
        labonair_settings::ThemeSettings::try_get(cx)
            .is_some_and(|settings| settings.tabs_chrome_layout() == TabsChromeLayout::Sidebar)
    }

    pub(crate) fn no_titlebar(cx: &gpui::App) -> bool {
        labonair_settings::ThemeSettings::try_get(cx)
            .is_some_and(|settings| settings.tabs_chrome_layout() != TabsChromeLayout::Top)
    }

    /// Whether the Tabs panel (and with it the sidebar footer) is on screen.
    pub(crate) fn tabs_panel_visible(&self) -> bool {
        self.docks.dock_of_panel("tabs").is_some_and(|position| {
            let dock = self.docks.dock(position);
            dock.is_open() && dock.active_name() == Some("tabs")
        })
    }

    /// Recompute [`WindowFrame::corner`] for this frame.
    pub(crate) fn update_corner(&mut self, window: &Window, cx: &gpui::App) {
        self.frame.corner = Self::no_titlebar(cx)
            .then(|| {
                let platform = Platform::current();
                let open = |position| {
                    let dock = self.docks.dock(position);
                    dock.is_open() && !dock.is_empty()
                };
                let (side, owner) = window_corner(
                    platform,
                    open(DockPosition::Left),
                    open(DockPosition::Right),
                );
                CornerInset {
                    side,
                    owner,
                    controls: controls_width(platform, window.is_fullscreen()),
                    rescue: Self::tabs_in_sidebar(cx) && !self.tabs_panel_visible(),
                }
            })
            .filter(|corner| corner.controls > 0.0 || corner.rescue);
    }

    /// The inset content: space for the window controls plus, when needed, the
    /// rescue buttons on their inner side.
    fn corner_content(
        &mut self,
        id: &'static str,
        corner: CornerInset,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = Palette::from_theme(self.theme.read(cx));
        let left = corner.side == ControlsSide::Left;
        let controls = div().flex_none().w(px(corner.controls)).h_full();
        let buttons = corner.rescue.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .px_1()
                .child(
                    icon_button_builder("corner-show-tabs", c, IconName::Tab)
                        .size(ButtonSize::Icon)
                        .tooltip("Show Tabs Sidebar")
                        .render()
                        .on_click(cx.listener(|_, _, _, cx| {
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::SET_DOCK_VISIBLE,
                                serde_json::json!({"dock": "tabs", "visible": true}),
                            )
                        })),
                )
                .children(self.frame.chrome.as_ref().map(|chrome| chrome.menu.clone()))
        });
        let content = div()
            .id(id)
            .flex()
            .items_center()
            .flex_shrink_0()
            .when(!left, |d| d.justify_end());
        let content = if left {
            content.child(controls).children(buttons)
        } else {
            content.children(buttons).child(controls)
        };
        match &self.frame.chrome {
            Some(chrome) => (chrome.drag_region)(content),
            None => content,
        }
    }

    /// A full-width drag strip for a surface with no bar of its own.
    pub(crate) fn corner_strip(
        &mut self,
        owner: CornerOwner,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let corner = self.frame.corner.filter(|corner| corner.owner == owner)?;
        Some(
            self.corner_content("corner-strip", corner, cx)
                .w_full()
                .h(px(STRIP_HEIGHT)),
        )
    }

    /// The window-move decoration for surfaces at the window top, only without
    /// a titlebar.
    pub(crate) fn window_drag_region(&self, cx: &gpui::App) -> Option<DragRegion> {
        self.frame
            .chrome
            .as_ref()
            .filter(|_| Self::no_titlebar(cx))
            .map(|chrome| chrome.drag_region.clone())
    }

    /// The top strip of a side dock: the window-controls inset on the corner
    /// dock, a plain window-drag strip on the other one.
    pub(crate) fn dock_top_strip(
        &mut self,
        owner: CornerOwner,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if let Some(strip) = self.corner_strip(owner, cx) {
            return Some(strip.into_any_element());
        }
        let drag = self.window_drag_region(cx)?;
        let c = Palette::from_theme(self.theme.read(cx));
        let id = match owner {
            CornerOwner::LeftDock => "left-dock-drag",
            _ => "right-dock-drag",
        };
        let strip = div()
            .id(id)
            .w_full()
            .flex_shrink_0()
            .h(Density::from_palette(&c).pane_bar_height());
        Some(drag(strip).into_any_element())
    }

    /// The inset for the pane bar in the corner, when the pane area owns it.
    pub(crate) fn corner_bar_inset(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(ControlsSide, impl IntoElement)> {
        let corner = self
            .frame
            .corner
            .filter(|corner| corner.owner == CornerOwner::Center)?;
        Some((
            corner.side,
            self.corner_content("corner-bar-inset", corner, cx).h_full(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane_group::PaneAxis;

    #[test]
    fn corner_owner_for_every_platform_and_dock_state() {
        use ControlsSide::{Left, Right};
        use CornerOwner::{Center, LeftDock, RightDock};
        for (left, right) in [(false, false), (true, false), (false, true), (true, true)] {
            let mac = if left { LeftDock } else { Center };
            assert_eq!(window_corner(Platform::MacOs, left, right), (Left, mac));
            let other = if right { RightDock } else { Center };
            for platform in [Platform::Windows, Platform::Linux] {
                assert_eq!(window_corner(platform, left, right), (Right, other));
            }
        }
    }

    #[test]
    fn only_panes_with_nothing_above_touch_the_top() {
        let column = Member::Axis(PaneAxis::new(
            2,
            SplitAxis::Vertical,
            vec![Member::Pane(20), Member::Pane(21)],
        ));
        let tree = Member::Axis(PaneAxis::new(
            1,
            SplitAxis::Horizontal,
            vec![Member::Pane(10), column],
        ));
        let top: Vec<_> = [10, 20, 21]
            .into_iter()
            .filter(|pane| touches_top(&tree, *pane))
            .collect();
        assert_eq!(top, [10, 20]);
    }

    #[test]
    fn corner_pane_follows_rows_to_the_side_and_columns_to_the_top() {
        let column = |id, a, b| {
            Member::Axis(PaneAxis::new(
                id,
                SplitAxis::Vertical,
                vec![Member::Pane(a), Member::Pane(b)],
            ))
        };
        let tree = Member::Axis(PaneAxis::new(
            1,
            SplitAxis::Horizontal,
            vec![column(2, 10, 11), column(3, 20, 21)],
        ));
        assert_eq!(corner_pane(&tree, ControlsSide::Left), Some(10));
        assert_eq!(corner_pane(&tree, ControlsSide::Right), Some(20));
    }
}
