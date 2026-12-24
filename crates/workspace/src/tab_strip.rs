// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Tab strip rendering: the horizontal strip, the vertical sidebar list and the
//! per-tab block.
//!
//! Tabs render as `TabStyle::Floating` blocks. Everything a block shows (label,
//! icon, status markers) comes from [`tab_display`], the one seam tab rendering
//! reads through, so pane-group names and hover lists extend it in one place.

use std::path::Path;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, point, px, App, AppContext, ClipboardItem, Context, Div, DragMoveEvent, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use labonair_commands_core::{CommandId, CommandTarget};
use labonair_settings::{Settings as _, TabsChromeLayout, ThemeSettings, WorkspaceSettings};
use labonair_ui_kit::{
    context_menu_with_exit, divider, floating_tab_strip, icon_button_builder, tab_drop_marker,
    tab_group_gap, tab_item, Axis, ButtonSize, Density, IconButtonBuilder, IconButtonShape,
    IconName, MenuItem, MotionExt, Palette, PaneLayoutStyle, SubmenuHoverSource, TabDensity,
    TabDropSide, TabIcon, TabItemBuilder, TabLayout, TabShape, TabStyle, Tooltip,
};

use crate::menu_slot::MenuSlot;
use crate::pane::PaneId;
use crate::pane_dnd::Payload;
use crate::pane_drop::tab_join_highlight;
use crate::pane_group_naming::group_label;
use crate::pane_kind::PaneKind;
use crate::pane_view::PaneDragChip;
use crate::tab_icons::{SshLink, TabIconQuery, TabIconRegistry};
use crate::tabs::{Tab, TabDiagnosticStatus, TabGitStatus};
use crate::{relative_path_under_root, DraggedPane, DraggedTab, NewTabSubmenu, Workspace};
use labonair_terminal::agent::AgentStatus;
use serde_json::{json, Value};

pub(crate) fn dispatch_tab_action(
    workspace: &Workspace,
    tab_id: u64,
    command: CommandId,
    args: Value,
    cx: &mut App,
) {
    let Some(tab) = workspace.tabs.read(cx).get(tab_id).map(|tab| tab.shared_id) else {
        return;
    };
    labonair_commands::dispatch_user_to(
        cx,
        command,
        args,
        CommandTarget {
            tab: Some(crate::command_exec::tab_public(tab)),
            ..CommandTarget::default()
        },
    );
}

pub(crate) fn dispatch_tab_select(workspace: &Workspace, tab_id: u64, cx: &mut App) {
    let Some(tab) = workspace.tabs.read(cx).get(tab_id).map(|tab| tab.shared_id) else {
        return;
    };
    labonair_commands::dispatch_user(
        cx,
        crate::command_ids::TAB_SELECT,
        json!({"id": crate::command_exec::tab_public(tab)}),
    );
}

/// Everything one tab block shows. The seam for tab rendering: both the
/// horizontal strip and the sidebar list read a tab only through this.
#[derive(Clone, Debug)]
pub(crate) struct TabDisplay {
    /// Title shown on the block (custom title, process title, cwd basename...).
    pub label: SharedString,
    /// Full text for the tooltip of a (possibly truncated) title.
    pub tooltip: SharedString,
    /// Tab icons, one per pane, with the focused pane first and at most three
    /// shown.
    pub icons: Vec<TabIcon>,
    /// Git status marker of an editor tab, when enabled in settings.
    pub status_color: Option<Hsla>,
    /// Diagnostics marker of an editor tab, when enabled in settings.
    pub diagnostic_color: Option<Hsla>,
    /// Number of panes in the tab (`1` for a plain tab). From two on the label
    /// and icon describe the group and the hover list is available.
    pub pane_count: usize,
    /// Unsaved-changes marker: an editor tab, or a group holding a dirty editor.
    pub dirty: bool,
    /// Agent-integration status badge (terminal tab running a coding agent).
    pub agent_status: Option<labonair_terminal::agent::AgentStatus>,
}

/// Resolve how `tab` is displayed. Reads settings and the theme, never mutates.
pub(crate) fn tab_display(tab: &Tab, workspace: &Workspace, cx: &App) -> TabDisplay {
    let c = Palette::from_theme(workspace.theme.read(cx));
    // A pane group names itself after its panes; a single pane keeps the tab's own label
    // and kind icon.
    let panes = workspace.tab_pane_ids(tab.id);
    let group = (panes.len() > 1).then(|| {
        let active = workspace.layouts.get(&tab.id).and_then(|l| l.active);
        group_label(
            &panes,
            &workspace.panes,
            active,
            tab.custom_title.as_deref(),
        )
    });
    let pane_count = panes.len();
    let label = SharedString::from(match &group {
        Some(g) => g.title.clone(),
        None => tab.label(),
    });
    let editor = tab.kind == PaneKind::Editor && group.is_none();
    let status_color = (editor
        && WorkspaceSettings::try_get(cx)
            .is_some_and(|settings| settings.show_editor_tab_git_status()))
    .then_some(tab.git_status)
    .flatten()
    .map(|status| match status {
        TabGitStatus::Added => c.success,
        TabGitStatus::Modified => c.warning,
        TabGitStatus::Deleted => c.error,
    });
    let diagnostic_color = (editor
        && WorkspaceSettings::try_get(cx)
            .is_some_and(|settings| settings.show_editor_tab_diagnostics()))
    .then_some(tab.diagnostic_status)
    .flatten()
    .map(|status| match status {
        TabDiagnosticStatus::Error => c.error,
        TabDiagnosticStatus::Warning => c.warning,
    });
    TabDisplay {
        icons: workspace.tab_icons(tab, &panes, cx),
        agent_status: workspace.tab_agent_badge(tab.id, cx),
        tooltip: label.clone(),
        label,
        status_color,
        diagnostic_color,
        pane_count,
        dirty: tab.dirty && (tab.kind == PaneKind::Editor || pane_count > 1),
    }
}

/// The settings that shape a tab block.
#[derive(Clone, Copy)]
pub(crate) struct TabLook {
    pub(crate) density: TabDensity,
    shape: TabShape,
    icon_count: usize,
    fill_space: bool,
}

/// Defaults apply before settings load.
pub(crate) fn tab_look(cx: &App) -> TabLook {
    let settings = ThemeSettings::try_get(cx);
    let (density, shape) = settings.map_or_else(Default::default, |s| {
        (
            // Compact UI density means compact tabs, anything else comfortable.
            TabDensity::from_setting(s.ui_density()),
            TabShape::from_setting(s.tab_shape()),
        )
    });
    TabLook {
        density,
        shape,
        icon_count: settings.map_or(3, ThemeSettings::tab_icon_count),
        fill_space: settings.is_some_and(ThemeSettings::tab_fill_space),
    }
}

impl TabLook {
    /// Fill mode splits the horizontal strip between unpinned tabs.
    pub(crate) fn fills(self, sidebar: bool, pinned: bool) -> bool {
        self.fill_space && !sidebar && !pinned
    }
}

/// The content and chrome every workspace tab block shares.
pub(crate) fn tab_block(
    id: impl Into<SharedString>,
    c: Palette,
    look: TabLook,
    layout: TabLayout,
    label: SharedString,
    icons: &[TabIcon],
    agent_status: Option<AgentStatus>,
) -> TabItemBuilder {
    let mut block = tab_item(id, c, label)
        .style(TabStyle::Floating)
        .density_shape(look.density, look.shape)
        .layout(layout)
        .leading_icons(icons.iter().take(look.icon_count).copied().collect());
    if let Some(status) = agent_status {
        block = block.badge(crate::agent_integration::badge(status, &c));
    }
    block
}

/// One line, clipped with an ellipsis. The title takes the slack so the close
/// button sits flush right in fill mode.
pub(crate) fn tab_title(label: SharedString, sidebar: bool, fill: bool) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .when(!sidebar && !fill, |d| d.max_w(px(180.0)))
        .child(label)
}

/// Sidebar and fill-mode sizing of a rendered tab block.
pub(crate) fn size_tab_block(
    row: Stateful<Div>,
    c: Palette,
    density: TabDensity,
    sidebar: bool,
    fill: bool,
) -> Stateful<Div> {
    row.when(sidebar, |row| {
        row.h(c.space(density.metrics().height + 4.0))
            .px(c.space(10.0))
            .text_size(c.control_space(13.0))
    })
    // Basis 0 + equal grow = equal widths; the floor keeps a crowded strip
    // scrolling instead of crushing titles.
    .when(fill, |row| {
        row.flex_1()
            .flex_shrink()
            .min_w(px(64.0))
            .max_w(c.space(214.0))
    })
}

/// The horizontal strip; it shrinks and scrolls, unlike the kit default.
pub(crate) fn horizontal_strip(id: &'static str, c: Palette, fill: bool) -> Stateful<Div> {
    floating_tab_strip(id, c, TabLayout::Horizontal)
        .flex_shrink()
        .min_w_0()
        .when(fill, |strip| strip.flex_1())
}

pub(crate) fn vertical_strip(id: &'static str, c: Palette, compact: bool) -> Stateful<Div> {
    floating_tab_strip(id, c, TabLayout::Vertical)
        .when(compact, |strip| strip.p(px(0.0)).gap(px(0.0)))
}

pub(crate) fn history_button(id: &'static str, c: Palette, icon: IconName) -> IconButtonBuilder {
    icon_button_builder(id, c, icon)
        .size(ButtonSize::Icon)
        .shape(IconButtonShape::Square)
}

pub(crate) fn new_tab_button(c: Palette) -> Stateful<Div> {
    icon_button_builder("tab-new", c, IconName::PlusBold)
        .size(ButtonSize::Icon)
        .shape(IconButtonShape::Square)
        .tooltip("New Tab")
        .render()
}

pub(crate) fn spaces_trigger(c: Palette, space: Option<String>) -> Stateful<Div> {
    let trigger = icon_button_builder("spaces-trigger", c, IconName::Box).size(ButtonSize::Default);
    match space {
        Some(name) => trigger.label(name),
        None => trigger,
    }
    .render()
    .max_w(px(140.0))
}

pub(crate) fn sidebar_new_tab_button(c: Palette) -> Stateful<Div> {
    icon_button_builder("sidebar-new-tab", c, IconName::PlusBold)
        .size(ButtonSize::Icon)
        .tooltip("New Tab")
        .render()
}

pub(crate) fn new_space_button(c: Palette) -> Stateful<Div> {
    icon_button_builder("sidebar-new-space", c, IconName::FolderAdd)
        .size(ButtonSize::Icon)
        .tooltip("New Space")
        .render()
}

pub(crate) fn sidebar_footer_row(c: Palette) -> Div {
    div()
        .flex_shrink_0()
        .border_t_1()
        .border_color(c.line_subtle)
        .p_1p5()
        .flex()
        .items_center()
        .gap_1()
}

/// `(showNavHistoryButtons, showTabBarButtons)`.
fn tab_bar_button_settings(cx: &App) -> (bool, bool) {
    WorkspaceSettings::try_get(cx)
        .map(|settings| {
            (
                settings.show_nav_history_buttons(),
                settings.show_tab_bar_buttons(),
            )
        })
        .unwrap_or((false, true))
}

impl Workspace {
    /// Icon of one pane, resolved by the tab-icon registry.
    pub(crate) fn pane_icon(&self, pane: PaneId, cx: &App) -> TabIcon {
        let mut query = TabIconQuery::new(self.pane_kind(pane, cx));
        if query.kind == PaneKind::Terminal {
            query.agent = self.panes.record(pane).and_then(|r| r.agent_icon);
            if let Some(process) = self
                .panes
                .record(pane)
                .and_then(|r| r.foreground_name.as_ref())
            {
                query = query.with_process(process);
            }
            let exit =
                self.panes
                    .terminal(pane)
                    .and_then(|p| match p.view.read(cx).handle().status() {
                        labonair_terminal::SessionStatus::Exited(code) => Some(code),
                        _ => None,
                    });
            if let Some(host) = self.pane_ssh_host(pane) {
                query.ssh = Some(SshLink {
                    lost: exit.is_some(),
                    host_icon: self
                        .host_view
                        .picker_rows(cx)
                        .into_iter()
                        .find(|r| r.id == host)
                        .and_then(|r| r.icon),
                });
            } else {
                query.failed = exit.is_some_and(|code| code != 0);
            }
        }
        TabIconRegistry::read(cx).resolve(&query)
    }

    /// Host id of the SSH session shown by terminal pane `pane`.
    pub(crate) fn pane_ssh_host(&self, pane: PaneId) -> Option<String> {
        self.panes.ssh(pane).map(|t| t.host_id.clone())
    }

    /// Icons of a tab: the focused pane in front, then the remaining panes by
    /// recent focus and open order. A tab without panes falls back to its kind.
    pub(crate) fn tab_icons(&self, tab: &Tab, panes: &[PaneId], cx: &App) -> Vec<TabIcon> {
        if panes.is_empty() {
            return vec![unloaded_tab_icon(tab.kind, tab.data.host_id.is_some(), cx)];
        }
        self.tab_pane_icon_order(tab.id, panes)
            .into_iter()
            .take(labonair_ui_kit::MAX_STACKED_ICONS)
            .map(|p| self.pane_icon(p, cx))
            .collect()
    }
}

/// Icon of a tab without live panes (a parked tab): its kind, and for a remote
/// terminal the SSH icon.
pub(crate) fn unloaded_tab_icon(kind: PaneKind, ssh: bool, cx: &App) -> TabIcon {
    let mut query = TabIconQuery::new(kind);
    query.ssh = (ssh && kind == PaneKind::Terminal).then(SshLink::default);
    TabIconRegistry::read(cx).resolve(&query)
}

/// Strip-local view state: scroll handles, the drag-over marker, the tab
/// menus and the tab being renamed.
#[derive(Default)]
pub(crate) struct TabStripState {
    /// Horizontal tab strip.
    pub scroll_h: ScrollHandle,
    /// Vertical sidebar list.
    pub scroll_v: ScrollHandle,
    /// The tab last scrolled into view per presentation (`[horizontal,
    /// vertical]`), so manual scrolling is not fought on every render.
    scrolled_to: [Option<u64>; 2],
    /// The block a tab drag hovers and the side an insertion would land on.
    /// Only meaningful while a drag is active.
    pub drop_target: Option<(u64, TabDropSide)>,
    /// Open tab context menu: `(tab id, anchor position)`.
    pub(crate) context_menu: MenuSlot<(u64, gpui::Point<gpui::Pixels>)>,
    /// Anchor position of the open "+" new-tab dropdown, if any.
    pub(crate) new_tab_menu: MenuSlot<gpui::Point<gpui::Pixels>>,
    /// Which of the new-tab dropdown's `SSH ▸` / `SFTP ▸` submenus is open.
    /// Held here (not as pure `:hover` state) so the two flyouts are mutually
    /// exclusive and can't overlap. Only meaningful while `new_tab_menu`.
    pub(crate) new_tab_submenu: Option<NewTabSubmenu>,
    /// Tab whose title is being edited in the shared name input.
    pub(crate) rename_tab: Option<u64>,
    /// Hover list of a pane-group tab (one shared popover).
    pub(crate) tab_hover: crate::tab_hover::TabHover,
}

/// Which side of `target` a reorder of `dragged` lands on, or `None` when the
/// drop would be rejected (same tab, different Space, pinned/unpinned mix).
/// `tabs` is `(id, space id, pinned)` in store order. Mirrors
/// `TabStore::reorder`, which moves the dragged tab into the target's slot.
pub(crate) fn drop_side(
    tabs: &[(u64, u64, bool)],
    dragged: u64,
    target: u64,
) -> Option<TabDropSide> {
    let from = tabs.iter().position(|t| t.0 == dragged)?;
    let to = tabs.iter().position(|t| t.0 == target)?;
    let (a, b) = (tabs[from], tabs[to]);
    if from == to || a.1 != b.1 || a.2 != b.2 {
        return None;
    }
    Some(if from < to {
        TabDropSide::After
    } else {
        TabDropSide::Before
    })
}

fn tab_drop_command_args(
    tabs: &[(u64, u64, bool)],
    dragged: u64,
    target: u64,
    public_tab: &str,
    index: usize,
) -> Option<Value> {
    drop_side(tabs, dragged, target)?;
    Some(json!({"tab": public_tab, "index": index}))
}

impl Workspace {
    /// Height of the horizontal tab strip, scaled with UI density.
    fn tab_bar_height(c: &Palette) -> gpui::Pixels {
        Density::from_palette(c).titlebar_height()
    }

    fn tab_bar_popup_anchor(
        click: gpui::Point<gpui::Pixels>,
        bar_height: gpui::Pixels,
        layout: TabsChromeLayout,
    ) -> gpui::Point<gpui::Pixels> {
        let anchor_y = match layout {
            TabsChromeLayout::Bottom => click.y - px(f32::from(bar_height) / 2.0),
            TabsChromeLayout::Top => bar_height,
            TabsChromeLayout::Sidebar => click.y,
        };
        point(click.x, anchor_y)
    }

    /// Render one tab block. `sidebar == true` lays it out for the vertical
    /// Tabs sidebar panel (full width, click-anchored menus, top-edge drop
    /// marker); `false` is the horizontal tab strip.
    pub(crate) fn render_tab(
        &self,
        tab: &Tab,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let c = Palette::from_theme(theme);
        let tab_bar_height = Self::tab_bar_height(&c);
        let tabs_chrome_layout = ThemeSettings::try_get(cx)
            .map(|settings| settings.tabs_chrome_layout())
            .unwrap_or(TabsChromeLayout::Top);
        let id = tab.id;
        let active = self.tabs.read(cx).active_id() == id;
        let display = tab_display(tab, self, cx);
        let layout = if sidebar {
            TabLayout::Vertical
        } else {
            TabLayout::Horizontal
        };
        let compact_sidebar = sidebar && self.pane_style(cx).0 == PaneLayoutStyle::Compact;
        let label = display.label.clone();
        let fill = tab_look(cx).fills(sidebar, tab.pinned);

        let label_content = match self.tab_strip.rename_tab.filter(|rid| *rid == id) {
            Some(_) => div()
                .on_key_down(cx.listener(Self::on_rename_key))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .w(px(180.0))
                .h(px(20.0))
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(c.primary)
                .flex()
                .items_center()
                .child(labonair_ui_kit::text_input(&self.rename_input, c))
                .into_any_element(),
            None => tab_title(label.clone(), sidebar, fill).into_any_element(),
        };

        let view = cx.entity();
        let look = tab_look(cx);
        let mut tab_item = tab_block(
            format!("workspace-tab-{id}"),
            c,
            look,
            layout,
            label.clone(),
            &display.icons,
            display.agent_status,
        )
        .edge_to_edge(compact_sidebar)
        .selected(active)
        .dirty(display.dirty)
        .peek(tab.kind == PaneKind::Editor && tab.peek)
        .pinned(tab.pinned)
        .status_color(display.status_color)
        .status_marker(display.diagnostic_color)
        .label_content(label_content)
        .on_activate({
            let view = view.clone();
            move |_window, app| {
                view.update(app, |this, cx| {
                    this.acknowledge_agent_badges(id, cx);
                    dispatch_tab_select(this, id, cx);
                });
            }
        })
        .on_navigate({
            let view = view.clone();
            move |forward, _window, app| {
                view.update(app, |this, cx| {
                    if let Some(target) = this.tabs.read(cx).adjacent_in_space(id, forward) {
                        dispatch_tab_select(this, target, cx);
                    }
                });
            }
        })
        .on_double_click({
            let view = view.clone();
            move |_window, app| {
                view.update(app, |this, cx| {
                    if this.tabs.read(cx).get(id).is_some_and(|tab| tab.peek) {
                        this.tabs
                            .update(cx, |store, cx| store.set_peek(id, false, cx));
                    } else {
                        dispatch_tab_action(
                            this,
                            id,
                            crate::command_ids::TAB_RENAME,
                            json!({}),
                            cx,
                        );
                    }
                });
            }
        });
        if !tab.pinned {
            tab_item = tab_item.on_close(move |_window, app| {
                view.update(app, |this, cx| {
                    dispatch_tab_action(this, id, crate::command_ids::TAB_CLOSE, json!({}), cx);
                });
            });
        }
        let icon = display.icons[0];
        let renaming = self.tab_strip.rename_tab == Some(id);
        let (join, strip_end) = self.tab_drop_hints(id, cx);
        let marker = self
            .tab_strip
            .drop_target
            .filter(|(target, _)| *target == id && cx.has_active_drag())
            .map(|(_, side)| tab_drop_marker(c, layout, side))
            .or_else(|| strip_end.then(|| tab_drop_marker(c, layout, TabDropSide::After)));
        size_tab_block(tab_item.render(), c, look.density, sidebar, fill)
            .when(!renaming && display.pane_count < 2, |row| {
                let tooltip = display.tooltip.clone();
                row.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            })
            .children(marker)
            .when_some(join, |row, verdict| {
                row.child(tab_join_highlight(c, verdict))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                let pos = window.mouse_position();
                let anchor = if sidebar {
                    point(pos.x, pos.y + px(14.0))
                } else {
                    let anchor =
                        Self::tab_bar_popup_anchor(pos, tab_bar_height, tabs_chrome_layout);
                    point(anchor.x - px(12.0), anchor.y)
                };
                this.tab_hover_changed(id, *hovered, anchor, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                    let y = if sidebar {
                        ev.position.y
                    } else {
                        Self::tab_bar_popup_anchor(ev.position, tab_bar_height, tabs_chrome_layout)
                            .y
                    };
                    this.open_tab_menu(id, point(ev.position.x, y), cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    if !this.tabs.read(cx).get(id).is_some_and(|tab| tab.pinned) {
                        dispatch_tab_action(this, id, crate::command_ids::TAB_CLOSE, json!({}), cx);
                    }
                }),
            )
            // The top titlebar arms a window move on a bubbled left press; a
            // tab press must start a tab drag, not drag the whole window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(
                DraggedTab {
                    id,
                    label: label.clone(),
                    icon,
                },
                move |dragged, grab, _, cx| {
                    cx.new(|_| PaneDragChip::new(dragged.label.clone(), dragged.icon, c, grab))
                },
            )
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DraggedPane>, window, cx| {
                    let hovered = ev.bounds.contains(&ev.event.position);
                    let drag = ev.drag(cx).clone();
                    this.tab_pane_drag_over(id, hovered, &drag, cx);
                    let payload = Payload::Pane {
                        pane: drag.pane_id,
                        tab: drag.tab_id,
                    };
                    this.tab_drag_spring(id, hovered, payload, window, cx);
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &DraggedPane, window, cx| {
                this.drop_pane_on_tab(dragged, id, window, cx);
            }))
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DraggedTab>, window, cx| {
                    let hovered = ev.bounds.contains(&ev.event.position);
                    let payload = Payload::Tab {
                        tab: ev.drag(cx).id,
                    };
                    this.tab_drag_spring(id, hovered, payload, window, cx);
                    let current = this.tab_strip.drop_target;
                    let next = if hovered {
                        let dragged = ev.drag(cx).id;
                        let tabs: Vec<_> = this
                            .tabs
                            .read(cx)
                            .tabs()
                            .iter()
                            .map(|t| (t.id, t.space_id, t.pinned))
                            .collect();
                        drop_side(&tabs, dragged, id).map(|side| (id, side))
                    } else if current.is_some_and(|(target, _)| target == id) {
                        None
                    } else {
                        return;
                    };
                    if next != current {
                        this.tab_strip.drop_target = next;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _window, cx| {
                this.clear_pane_dnd(cx);
                let (tabs, public_tab, index) = {
                    let store = this.tabs.read(cx);
                    let Some(target) = store.get(id) else {
                        return;
                    };
                    let Some(dragged_tab) = store.get(dragged.id) else {
                        return;
                    };
                    let Some(index) = store
                        .tabs_in_space(target.space_id)
                        .iter()
                        .position(|tab| tab.id == id)
                    else {
                        return;
                    };
                    (
                        store
                            .tabs()
                            .iter()
                            .map(|tab| (tab.id, tab.space_id, tab.pinned))
                            .collect::<Vec<_>>(),
                        crate::command_exec::tab_public(dragged_tab.shared_id),
                        index,
                    )
                };
                let Some(args) = tab_drop_command_args(&tabs, dragged.id, id, &public_tab, index)
                else {
                    return;
                };
                labonair_commands::dispatch_user(cx, crate::command_ids::TAB_MOVE, args);
            }))
            .motion_fade_in(("tab-in", id), c)
    }

    /// Back / forward buttons (`showNavHistoryButtons`): editor history in an
    /// editor, otherwise previous / next tab.
    fn tab_history_buttons(
        &mut self,
        can_cycle_tabs: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = Palette::from_theme(self.theme.read(cx));
        let editor_history = self.active_editor_history_state(cx);
        let (can_go_back, can_go_forward) =
            editor_history.unwrap_or((can_cycle_tabs, can_cycle_tabs));
        let history_buttons_active = editor_history.is_some();
        let workspace = cx.entity();
        let previous = history_button("tab-previous", c, IconName::ArrowLeft)
            .disabled(!can_go_back)
            .tooltip(if history_buttons_active {
                "Back"
            } else {
                "Previous Tab"
            })
            .render()
            .when(can_go_back, |button| {
                button.on_click({
                    let workspace = workspace.clone();
                    move |_, _window, app| {
                        workspace.update(app, |this, cx| {
                            if history_buttons_active {
                                if let Some((_, pane)) = this.active_pane(cx) {
                                    let pane = this.public_pane_id(pane);
                                    labonair_commands::dispatch_user_to(
                                        cx,
                                        labonair_editor::command_ids::GO_BACK,
                                        json!({}),
                                        CommandTarget {
                                            pane: Some(pane),
                                            ..CommandTarget::default()
                                        },
                                    );
                                }
                            } else {
                                labonair_commands::dispatch_user(
                                    cx,
                                    crate::command_ids::TAB_PREV,
                                    json!({}),
                                );
                            }
                        });
                    }
                })
            });
        let next = history_button("tab-next", c, IconName::ArrowRight)
            .disabled(!can_go_forward)
            .tooltip(if history_buttons_active {
                "Forward"
            } else {
                "Next Tab"
            })
            .render()
            .when(can_go_forward, |button| {
                button.on_click({
                    let workspace = workspace.clone();
                    move |_, _window, app| {
                        workspace.update(app, |this, cx| {
                            if history_buttons_active {
                                if let Some((_, pane)) = this.active_pane(cx) {
                                    let pane = this.public_pane_id(pane);
                                    labonair_commands::dispatch_user_to(
                                        cx,
                                        labonair_editor::command_ids::GO_FORWARD,
                                        json!({}),
                                        CommandTarget {
                                            pane: Some(pane),
                                            ..CommandTarget::default()
                                        },
                                    );
                                }
                            } else {
                                labonair_commands::dispatch_user(
                                    cx,
                                    crate::command_ids::TAB_NEXT,
                                    json!({}),
                                );
                            }
                        });
                    }
                })
            });
        div()
            .id("tab-navigation")
            .flex()
            .items_center()
            .child(previous)
            .child(next)
    }

    /// The horizontal tab strip, rendered above the workspace or statusbar.
    pub fn render_tab_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let c = Palette::from_theme(theme);
        let tab_bar_height = Self::tab_bar_height(&c);
        let active_space_id = self.spaces.read(cx).active_id();
        // Only the active Space's tabs show in the horizontal strip — every
        // other Space's tabs stay alive but out of sight until
        // switched to. The sidebar's `render_tab_list_vertical` intentionally
        // shows every Space's tabs at once, grouped into sections instead.
        let tabs: Vec<Tab> = self
            .tabs
            .read(cx)
            .tabs_in_space(active_space_id)
            .into_iter()
            .cloned()
            .collect();
        let pinned_tabs: Vec<Tab> = tabs.iter().filter(|tab| tab.pinned).cloned().collect();
        let unpinned_tabs: Vec<Tab> = tabs.iter().filter(|tab| !tab.pinned).cloned().collect();

        // Keep the selected tab in view: once per selection change, so manual
        // scrolling is not undone on every render. The group gap is a child of
        // the strip too, so it shifts the index of the unpinned tabs.
        let active_id = self.tabs.read(cx).active_id();
        let has_gap = !pinned_tabs.is_empty() && !unpinned_tabs.is_empty();
        if self.tab_strip.scrolled_to[0] != Some(active_id) {
            if let Some(ix) = pinned_tabs
                .iter()
                .position(|t| t.id == active_id)
                .or_else(|| {
                    unpinned_tabs
                        .iter()
                        .position(|t| t.id == active_id)
                        .map(|ix| ix + pinned_tabs.len() + usize::from(has_gap))
                })
            {
                self.tab_strip.scroll_h.scroll_to_item(ix);
                self.tab_strip.scrolled_to[0] = Some(active_id);
            }
        }

        let active_space = self.spaces.read(cx).active().cloned();
        let (show_nav_history_buttons, show_tab_bar_buttons) = tab_bar_button_settings(cx);
        let layout = ThemeSettings::try_get(cx)
            .map(|settings| settings.tabs_chrome_layout())
            .unwrap_or(TabsChromeLayout::Top);
        let history = self.tab_history_buttons(tabs.len() > 1, cx);
        let new_tab = new_tab_button(c).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                this.open_new_tab_menu(
                    Self::tab_bar_popup_anchor(ev.position, tab_bar_height, layout),
                    cx,
                );
            }),
        );

        let spaces_trigger = spaces_trigger(c, active_space.map(|space| space.name)).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.open_space_picker(
                    Self::tab_bar_popup_anchor(ev.position, tab_bar_height, layout),
                    crate::spaces_ui::SpacePickerMode::List,
                    window,
                    cx,
                );
            }),
        );

        let fill_tabs = tab_look(cx).fill_space;
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(tab_bar_height)
            .w_full()
            .flex_shrink_0()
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
            .when(show_nav_history_buttons, |bar| bar.child(history.h_full()))
            .when(show_tab_bar_buttons, |bar| bar.child(spaces_trigger))
            .child(
                horizontal_strip("tab-strip", c, fill_tabs)
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_strip.scroll_h)
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedTab>, _window, _cx| {
                            this.auto_scroll_strip(false, ev.bounds, ev.event.position);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedPane>, _window, _cx| {
                            this.auto_scroll_strip(false, ev.bounds, ev.event.position);
                        },
                    ))
                    .children(pinned_tabs.iter().map(|t| self.render_tab(t, false, cx)))
                    .when(has_gap, |strip| {
                        strip.child(tab_group_gap(c, TabLayout::Horizontal))
                    })
                    .children(unpinned_tabs.iter().map(|t| self.render_tab(t, false, cx))),
            )
            .when(show_tab_bar_buttons, |bar| bar.child(new_tab))
    }

    /// Open the tab context menu for `id` at `anchor`.
    pub(crate) fn open_tab_menu(
        &mut self,
        id: u64,
        anchor: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.tab_strip.context_menu.open((id, anchor));
        self.close_new_tab_menu(cx);
        self.close_space_picker(cx);
    }

    /// Open the "+" new-tab dropdown at `anchor`.
    pub(crate) fn open_new_tab_menu(
        &mut self,
        anchor: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.tab_strip.new_tab_menu.open(anchor);
        self.tab_strip.new_tab_submenu = None;
        self.close_tab_menu(cx);
        self.close_space_picker(cx);
    }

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

    /// The "+" new-tab dropdown: Terminal / Editor / Preview / Git Graph, then
    /// `SSH ▸` / `SFTP ▸` submenus listing the recent hosts (name + address)
    /// with an "All hosts…" entry each.
    pub(crate) fn render_new_tab_menu(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let recent = self.recent_host_picker_rows(cx, 5);
        let view = cx.entity();
        let open_sub = self.tab_strip.new_tab_submenu;

        // Hover wiring for a controlled `SSH ▸` / `SFTP ▸` submenu: entering
        // the trigger or its flyout opens that one (which closes the other,
        // since only one id is held); leaving the flyout closes it. Leaving
        // the trigger is deliberately ignored — the pointer is usually on its
        // way into the flyout.
        let submenu_cb = |which: NewTabSubmenu| {
            let v = view.clone();
            move |src: SubmenuHoverSource, hovered: bool, _w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    let changed = if hovered {
                        let was = this.tab_strip.new_tab_submenu;
                        this.tab_strip.new_tab_submenu = Some(which);
                        was != Some(which)
                    } else if src == SubmenuHoverSource::Flyout
                        && this.tab_strip.new_tab_submenu == Some(which)
                    {
                        this.tab_strip.new_tab_submenu = None;
                        true
                    } else {
                        false
                    };
                    if changed {
                        cx.notify();
                    }
                });
            }
        };

        // Recent-host rows for one protocol submenu (`ssh == false` → SFTP),
        // followed by a separator and the protocol's "All hosts…" entry.
        let host_items = |ssh: bool| -> Vec<MenuItem> {
            let proto = if ssh { "ssh" } else { "sftp" };
            let mut sub: Vec<MenuItem> = Vec::new();
            if recent.is_empty() {
                sub.push(MenuItem::new(format!("nt-{proto}-empty"), "No hosts yet").disabled(true));
            } else {
                for row in &recent {
                    let (id, name, subtitle) =
                        (row.id.clone(), row.name.clone(), row.subtitle.clone());
                    sub.push(
                        MenuItem::new(SharedString::from(format!("nt-{proto}-{id}")), name)
                            .icon(if ssh {
                                IconName::Server
                            } else {
                                IconName::Cloud
                            })
                            .detail(subtitle)
                            .on_click({
                                let v = view.clone();
                                move |_, _w, cx| {
                                    let id = id.clone();
                                    v.update(cx, |this, cx| {
                                        this.close_new_tab_menu(cx);
                                        labonair_commands::dispatch_user(
                                            cx,
                                            if ssh {
                                                labonair_hosts::command_ids::NEW_SSH_TAB
                                            } else {
                                                labonair_hosts::command_ids::NEW_SFTP_TAB
                                            },
                                            json!({"host": id}),
                                        );
                                    })
                                }
                            }),
                    );
                }
            }
            sub.push(MenuItem::separator());
            sub.push(
                MenuItem::new(format!("nt-{proto}-all"), "All hosts\u{2026}")
                    .icon(IconName::Server)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_new_tab_menu(cx);
                                labonair_commands::dispatch_user(
                                    cx,
                                    labonair_hosts::command_provider::OPEN,
                                    json!({}),
                                );
                            })
                        }
                    }),
            );
            sub
        };

        let items: Vec<MenuItem> = vec![
            MenuItem::new("nt-term", "Terminal")
                .icon(IconName::ToolTerminal)
                .keybind(["\u{2318}", "T"])
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::TAB_NEW_TERMINAL,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::new("nt-editor", "Editor")
                .icon(IconName::Pencil)
                .keybind(["\u{2318}", "E"])
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::TAB_NEW_EDITOR,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::new("nt-gitgraph", "Git Graph")
                .icon(IconName::GitBranch)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_new_tab_menu(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                labonair_git::command_provider::open_graph_descriptor().id,
                                json!({}),
                            );
                        })
                    }
                }),
            MenuItem::separator(),
            MenuItem::submenu("nt-ssh", "SSH", host_items(true))
                .icon(IconName::Server)
                .submenu_control(
                    open_sub == Some(NewTabSubmenu::Ssh),
                    submenu_cb(NewTabSubmenu::Ssh),
                ),
            MenuItem::submenu("nt-sftp", "SFTP", host_items(false))
                .icon(IconName::Cloud)
                .submenu_control(
                    open_sub == Some(NewTabSubmenu::Sftp),
                    submenu_cb(NewTabSubmenu::Sftp),
                ),
        ];

        let dismiss = {
            let v = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.close_new_tab_menu(cx);
                    cx.notify()
                })
            }
        };
        context_menu_with_exit(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            closing,
            dismiss,
            items,
        )
    }

    pub(crate) fn render_context_menu(
        &mut self,
        id: u64,
        pos: gpui::Point<gpui::Pixels>,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.tabs.read(cx).get(id).cloned();
        let kind = tab.as_ref().map(|t| t.kind);
        let is_peek = tab.as_ref().map(|t| t.peek).unwrap_or(false);
        let is_pinned = tab.as_ref().is_some_and(|tab| tab.pinned);
        let plural = kind.map(|k| k.plural_label().to_string());
        let space_id = tab
            .as_ref()
            .map(|tab| tab.space_id)
            .unwrap_or_else(|| self.spaces.read(cx).active_id());
        let file_path = tab
            .as_ref()
            .filter(|tab| tab.kind == PaneKind::Editor && tab.data.host_id.is_none())
            .and_then(|tab| tab.data.path.as_deref())
            .filter(|path| Path::new(path).is_absolute())
            .map(str::to_string);
        let editor_editability = self
            .editors
            .get(&id)
            .and_then(|editor| editor.read(cx).editability());
        let project_root = self
            .spaces
            .read(cx)
            .get(space_id)
            .and_then(|space| space.identity.project_root())
            .map(Path::to_path_buf);
        let relative_file_path = file_path
            .as_deref()
            .and_then(|path| relative_path_under_root(Path::new(path), project_root.as_deref()?));
        let space_tabs: Vec<Tab> = self
            .tabs
            .read(cx)
            .tabs_in_space(space_id)
            .into_iter()
            .cloned()
            .collect();
        let tab_index = space_tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
        let multi = space_tabs.len() > 1;
        let can_close_left = tab_index > 0;
        let can_close_right = tab_index + 1 < space_tabs.len();
        let has_clean_tabs = space_tabs.iter().any(|tab| !tab.dirty);
        let view = cx.entity();

        let mut items: Vec<MenuItem> = Vec::new();
        if let (Some(PaneKind::Editor), Some(editability)) = (kind, editor_editability) {
            let (label, checked, disabled) = match editability {
                labonair_editor::EditorEditability::Editable => {
                    ("Make Tab Read-Only", false, false)
                }
                labonair_editor::EditorEditability::TemporarilyReadOnly => {
                    ("Make Tab Editable", true, false)
                }
                labonair_editor::EditorEditability::ReadOnly => ("Read-Only", true, true),
            };
            items.push(
                MenuItem::new("toggle-tab-read-only", label)
                    .icon(IconName::Lock)
                    .checked(checked)
                    .disabled(disabled)
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                dispatch_tab_action(
                                    this,
                                    id,
                                    labonair_editor::command_ids::TOGGLE_READ_ONLY,
                                    json!({}),
                                    cx,
                                );
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        if let Some(path) = file_path.as_deref() {
            items.push(
                MenuItem::new("copy-file-path", "Copy Path")
                    .icon(IconName::Copy)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            if let Some(relative_path) = relative_file_path {
                items.push(
                    MenuItem::new("copy-relative-file-path", "Copy Relative Path").on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(relative_path.clone()));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
                );
            }
            items.push(
                MenuItem::new("reveal-file", "Reveal in File Manager")
                    .icon(IconName::FolderOpen)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            cx.reveal_path(Path::new(&path));
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            if let Some(directory) = Path::new(path).parent().map(|path| path.to_path_buf()) {
                items.push(
                    MenuItem::new("open-file-terminal", "Open Terminal in File Directory")
                        .icon(IconName::Terminal)
                        .on_click({
                            let view = view.clone();
                            let directory = directory.to_string_lossy().into_owned();
                            move |_, _window, cx| {
                                view.update(cx, |this, cx| {
                                    this.close_tab_menu(cx);
                                    labonair_commands::dispatch_user(
                                        cx,
                                        crate::command_ids::TAB_NEW_TERMINAL,
                                        json!({"cwd": directory}),
                                    );
                                });
                            }
                        }),
                );
            }
            items.push(
                MenuItem::new("open-file-history", "File History")
                    .icon(IconName::Diff)
                    .on_click({
                        let view = view.clone();
                        let path = path.to_string();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                this.open_file_history_tab(path.clone(), cx);
                                cx.notify();
                            });
                        }
                    }),
            );
            items.push(MenuItem::separator());
        }
        if kind == Some(PaneKind::Editor) && is_peek {
            items.push(
                MenuItem::new("keep", "Keep Tab Open")
                    .icon(IconName::Eye)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_tab_menu(cx);
                                this.tabs.update(cx, |s, cx| s.set_peek(id, false, cx));
                            })
                        }
                    }),
            );
        }
        items.push(
            MenuItem::new(
                "toggle-pin-tab",
                if is_pinned { "Unpin Tab" } else { "Pin Tab" },
            )
            .icon(IconName::Pin)
            .on_click({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.close_tab_menu(cx);
                        dispatch_tab_action(
                            this,
                            id,
                            if is_pinned {
                                crate::command_ids::TAB_UNPIN
                            } else {
                                crate::command_ids::TAB_PIN
                            },
                            json!({}),
                            cx,
                        );
                    });
                }
            }),
        );
        items.push(
            MenuItem::new("rename", "Rename")
                .icon(IconName::Pencil)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_RENAME,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("dup", "Duplicate")
                .icon(IconName::Copy)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_DUPLICATE,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(MenuItem::separator());
        items.extend(self.pane_menu_items(id, &view, cx));
        items.push(MenuItem::separator());
        let focused = self.focused_pane(id);
        let hosted_items = if self.panes.terminal(focused).is_some() {
            crate::host_sessions::hosted_menu_specs()
        } else {
            Vec::new()
        };
        if !hosted_items.is_empty() {
            for (item_id, label, action) in hosted_items {
                items.push(MenuItem::new(item_id, label).on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            this.run_hosted_action(focused, action, w, cx)
                        })
                    }
                }));
            }
            items.push(MenuItem::separator());
        }
        // `MenuItem::keybind` renders the item's live binding as
        // `Kbd` chips, resolved through the user's `keymap.json` overrides.
        let close_keys = cx
            .try_global::<labonair_command_palette_core::KeybindDisplay>()
            .map(|g| g.keys_for(crate::command_ids::TAB_CLOSE, Some("cmd-w")))
            .unwrap_or_default();
        items.push(
            MenuItem::new("close", "Close")
                .keybind(close_keys)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("others", "Close Others")
                .disabled(!multi)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_OTHERS,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("left", "Close Left")
                .disabled(!can_close_left)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_LEFT,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("right", "Close Right")
                .disabled(!can_close_right)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_RIGHT,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(
            MenuItem::new("clean", "Close Clean")
                .disabled(!has_clean_tabs)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_CLEAN,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        );
        items.push(MenuItem::new("all", "Close All").on_click({
            let v = view.clone();
            move |_, _w, cx| {
                v.update(cx, |this, cx| {
                    this.close_tab_menu(cx);
                    dispatch_tab_action(this, id, crate::command_ids::TAB_CLOSE_ALL, json!({}), cx);
                })
            }
        }));
        if multi {
            if let (Some(_kind), Some(pl)) = (kind, plural) {
                items.push(MenuItem::new("kind", format!("Close All {pl}")).on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            dispatch_tab_action(
                                this,
                                id,
                                crate::command_ids::TAB_CLOSE_KIND,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }));
            }
        }

        let dismiss = {
            let v = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.close_tab_menu(cx);
                    cx.notify()
                })
            }
        };
        context_menu_with_exit(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            closing,
            dismiss,
            items,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_test_support::{active_tab, install, open_terminal};
    use crate::test_fixture::Fixture;
    use gpui::TestAppContext;

    // (id, space id, pinned) in store order.
    const TABS: [(u64, u64, bool); 5] = [
        (1, 1, true),
        (2, 1, true),
        (3, 1, false),
        (4, 1, false),
        (5, 2, false),
    ];

    #[test]
    fn drop_marker_follows_the_reorder_direction() {
        assert_eq!(drop_side(&TABS, 3, 4), Some(TabDropSide::After));
        assert_eq!(drop_side(&TABS, 4, 3), Some(TabDropSide::Before));
        assert_eq!(drop_side(&TABS, 1, 2), Some(TabDropSide::After));
    }

    #[test]
    fn tab_bar_popup_anchor_tracks_each_layout() {
        assert_eq!(
            Workspace::tab_bar_popup_anchor(
                point(px(700.0), px(780.0)),
                px(40.0),
                TabsChromeLayout::Bottom,
            ),
            point(px(700.0), px(760.0))
        );
        assert_eq!(
            Workspace::tab_bar_popup_anchor(
                point(px(700.0), px(20.0)),
                px(40.0),
                TabsChromeLayout::Top,
            ),
            point(px(700.0), px(40.0))
        );
        assert_eq!(
            Workspace::tab_bar_popup_anchor(
                point(px(700.0), px(580.0)),
                px(40.0),
                TabsChromeLayout::Sidebar,
            ),
            point(px(700.0), px(580.0))
        );
    }

    #[test]
    fn drop_marker_hides_for_rejected_drops() {
        // Onto itself.
        assert_eq!(drop_side(&TABS, 3, 3), None);
        // Pinned onto unpinned and back.
        assert_eq!(drop_side(&TABS, 1, 3), None);
        assert_eq!(drop_side(&TABS, 4, 2), None);
        // Across spaces.
        assert_eq!(drop_side(&TABS, 4, 5), None);
        // Unknown ids.
        assert_eq!(drop_side(&TABS, 9, 3), None);
        assert_eq!(drop_side(&TABS, 3, 9), None);
    }

    #[test]
    fn tab_drop_command_rejects_cross_space_targets() {
        assert_eq!(tab_drop_command_args(&TABS, 4, 5, "tab:4", 0), None);
        assert_eq!(
            tab_drop_command_args(&TABS, 3, 4, "tab:3", 1),
            Some(json!({"tab": "tab:3", "index": 1}))
        );
    }

    #[gpui::test]
    fn tab_strip_close_click_dispatches_tab_close(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let tab = active_tab(&fixture, cx);
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_tab_action(workspace, tab, crate::command_ids::TAB_CLOSE, json!({}), cx);
        });
        fixture.wait(cx, "the tab close command", |workspace, cx| {
            workspace.tabs.read(cx).get(tab).is_none()
        });
    }

    #[gpui::test]
    fn tab_strip_select_click_dispatches_tab_select(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let terminal = active_tab(&fixture, cx);
        fixture.workspace.update_in(cx, |workspace, window, cx| {
            workspace.new_editor_tab(window, cx)
        });
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_tab_select(workspace, terminal, cx);
        });
        fixture.wait(cx, "the tab select command", |workspace, cx| {
            workspace.tabs.read(cx).active_id() == terminal
        });
    }
}
