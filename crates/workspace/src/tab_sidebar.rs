// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The vertical tab list of the Tabs sidebar panel and its footer.

use crate::tabs::Tab;
use crate::{DraggedPane, DraggedTab, Workspace};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, Context, DragMoveEvent, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, StatefulInteractiveElement, Styled,
};
use labonair_ui_kit::{divider, tab_group_gap, Axis, Palette, PaneLayoutStyle, TabLayout};

use crate::tab_strip::{
    new_space_button, sidebar_footer_row, sidebar_new_tab_button, tab_bar_button_settings,
    vertical_strip,
};

impl Workspace {
    /// The vertical tab list shown in the Tabs sidebar panel when
    /// `tabsLocation == "sidebar"`. Same behaviour as [`Workspace::render_tab_bar`]
    /// (select / close / reorder / rename / context menu), stacked in a column
    /// with a "New Space" footer. The new-tab / context menus themselves are
    /// rendered by [`Workspace::render`], anchored at the click position.
    pub(crate) fn render_tab_list_vertical(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let border = c.line_subtle;
        let spaces = self.spaces.read(cx).spaces().to_vec();
        let tabs = self.tabs.read(cx).tabs().to_vec();
        let active_id = self.tabs.read(cx).active_id();
        let compact_layout = self.pane_style(cx).0 == PaneLayoutStyle::Compact;

        // Grouped into a collapsible section per Space — the same
        // data and row component the Spaces popover uses, just expanded
        // inline instead of in a floating card. `scroll_ix` counts the direct
        // children of the scroll container so the active tab can be revealed.
        let mut groups: Vec<gpui::AnyElement> = Vec::with_capacity(spaces.len() * 2);
        let mut scroll_ix = None;
        let last_space_idx = spaces.len().saturating_sub(1);
        for (idx, space) in spaces.iter().enumerate() {
            let space_tabs: Vec<&Tab> = tabs.iter().filter(|t| t.space_id == space.id).collect();
            groups.push(
                self.render_space_header(space, space_tabs.len(), false, true, cx)
                    .into_any_element(),
            );
            if !self.spaces_ui.collapsed.contains(&space.id) {
                groups.extend(self.render_parked_tabs(space, true, cx));
                let has_gap =
                    space_tabs.iter().any(|t| t.pinned) && space_tabs.iter().any(|t| !t.pinned);
                let mut gap_done = false;
                for tab in space_tabs {
                    if has_gap && !tab.pinned && !gap_done {
                        gap_done = true;
                        groups.push(tab_group_gap(c, TabLayout::Vertical).into_any_element());
                    }
                    if tab.id == active_id {
                        scroll_ix = Some(groups.len());
                    }
                    groups.push(self.render_tab(tab, true, cx).into_any_element());
                }
            }
            if idx != last_space_idx {
                groups.push(
                    divider(Axis::Horizontal, border)
                        .when(!compact_layout, |line| line.my_1())
                        .into_any_element(),
                );
            }
        }
        if self.tab_strip.scrolled_to[1] != Some(active_id) {
            if let Some(ix) = scroll_ix {
                self.tab_strip.scroll_v.scroll_to_item(ix);
                self.tab_strip.scrolled_to[1] = Some(active_id);
            }
        }
        // Recent Projects lives in the "New Space" dropdown (`sidebar-new-space`)
        // here, not inline — the horizontal Spaces popover still shows it inline
        // since it has no equivalent creation dropdown of its own.

        div()
            .flex()
            .flex_col()
            .min_h_0()
            .h_full()
            .w_full()
            .on_drag_move(
                cx.listener(|this, ev: &DragMoveEvent<DraggedPane>, _window, cx| {
                    let hovered = ev.bounds.contains(&ev.event.position);
                    let drag = ev.drag(cx).clone();
                    this.strip_pane_drag_over(hovered, &drag, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedPane, window, cx| {
                this.drop_pane_on_strip(dragged, window, cx);
            }))
            .child(
                vertical_strip("sidebar-tab-list", c, compact_layout)
                    .flex_1()
                    .flex_shrink()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.tab_strip.scroll_v)
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedTab>, _window, _cx| {
                            this.auto_scroll_strip(true, ev.bounds, ev.event.position);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedPane>, _window, _cx| {
                            this.auto_scroll_strip(true, ev.bounds, ev.event.position);
                        },
                    ))
                    .children(groups),
            )
            .child(self.render_sidebar_footer(cx))
            .into_any_element()
    }

    /// The sidebar's bottom row. With the tabs in the sidebar there is no
    /// titlebar, so its controls and the global menu live here (ADR 0002).
    fn render_sidebar_footer(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let c = Palette::from_theme(self.theme.read(cx));
        let (show_nav_history_buttons, show_tab_bar_buttons) = tab_bar_button_settings(cx);
        let in_sidebar = Self::tabs_in_sidebar(cx);
        let space = self.spaces.read(cx).active_id();
        let can_cycle_tabs = self.tabs.read(cx).tabs_in_space(space).len() > 1;
        let history = (in_sidebar && show_nav_history_buttons)
            .then(|| self.tab_history_buttons(can_cycle_tabs, cx));
        let new_tab = (in_sidebar && show_tab_bar_buttons).then(|| {
            sidebar_new_tab_button(c).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    this.open_new_tab_menu(ev.position, cx);
                }),
            )
        });
        // While the panel is off screen the window corner carries the menu.
        let menu = self
            .frame
            .chrome
            .as_ref()
            .filter(|_| in_sidebar && self.tabs_panel_visible())
            .map(|chrome| chrome.menu.clone());
        sidebar_footer_row(c)
            .children(history)
            .child(div().flex_1())
            .children(new_tab)
            .child(new_space_button(c).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.open_space_picker(
                        ev.position,
                        crate::spaces_ui::SpacePickerMode::New,
                        window,
                        cx,
                    );
                }),
            ))
            .children(menu)
    }
}
