// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Spaces UI: the Spaces popover, space headers, the Recent Projects section,
//! the per-space "..." menu and the sidebar "New Space" dropdown.
//!
//! Rows are ui-kit `ListItem`s (28 px, `radius.md`, accent hover, the active
//! space on the selected fill with a semibold label); there is no colour badge.
//! Surfaces open through [`crate::menu_slot::MenuSlot`], so every dismissal
//! fades out instead of vanishing.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, Context, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window,
};
use labonair_commands_core::{CommandId, CommandTarget};
use labonair_ui_kit::{
    context_menu_with_focus, divider, icon_button_builder, list_header, popover_with_exit, Axis,
    ButtonSize, IconButtonShape, IconName, ListItem, MenuItem, Palette, PaneLayoutStyle,
};

use crate::recent_projects;
use crate::spaces::Space;
use crate::Workspace;
use serde_json::{json, Value};

pub(crate) fn dispatch_space_action(
    workspace: &Workspace,
    id: crate::spaces::SpaceId,
    command: CommandId,
    args: Value,
    cx: &mut gpui::App,
) {
    let Some(space) = workspace
        .spaces
        .read(cx)
        .get(id)
        .map(|space| space.shared_id)
    else {
        return;
    };
    if matches!(
        command,
        crate::command_ids::SPACE_SWITCH | crate::command_ids::SPACE_JOIN
    ) {
        labonair_commands::dispatch_user(cx, command, args);
    } else {
        labonair_commands::dispatch_user_to(
            cx,
            command,
            args,
            CommandTarget {
                space: Some(crate::command_exec::space_public(space)),
                ..CommandTarget::default()
            },
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpacePickerMode {
    List,
    New,
}

#[derive(Clone, Copy)]
pub(crate) struct SpacePickerState {
    pub anchor: gpui::Point<gpui::Pixels>,
    pub mode: SpacePickerMode,
}

/// Width of the Spaces popover and the sidebar "New Space" dropdown.
const POPOVER_WIDTH: f32 = 300.0;
/// The popover list scrolls past this height; the footer stays pinned.
const POPOVER_MAX_HEIGHT: f32 = 420.0;
/// Left indent of tab rows and recent-project rows under their header.
const NESTED_INDENT: f32 = 28.0;

pub(crate) fn space_chevron(c: Palette, collapsed: bool, sidebar: bool) -> impl IntoElement {
    if collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    }
    .svg(c.muted)
    .size(px(if sidebar { 15.0 } else { 13.0 }))
}

pub(crate) fn space_tab_count(c: Palette, count: usize, sidebar: bool, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(labonair_ui_kit::ui_text(
            cx,
            if sidebar { 12.0 } else { 11.0 },
        ))
        .text_color(c.muted)
        .child(count.to_string())
}

/// The actions button, visible while the header row is hovered.
pub(crate) fn space_more_button(id: impl Into<ElementId>, c: Palette) -> Stateful<Div> {
    icon_button_builder(id, c, IconName::Ellipsis)
        .size(ButtonSize::IconXs)
        .shape(IconButtonShape::Square)
        .tooltip("Space actions")
        .render()
        .invisible()
        .tab_index(-1)
        .group_hover("space-row", |s| s.visible())
}

pub(crate) fn style_space_header(
    row: Stateful<Div>,
    c: Palette,
    sidebar: bool,
    compact: bool,
) -> Stateful<Div> {
    let row = if sidebar {
        row.min_h(c.control_space(32.0))
            .px(c.space(10.0))
            .text_size(c.control_space(14.0))
    } else {
        row
    };
    if compact { row.rounded(px(0.0)) } else { row }.group("space-row")
}

impl Workspace {
    /// `Space: Rename`: open the Spaces popover on space `id` and start its
    /// inline rename (the same field the "..." menu's Rename uses).
    pub(crate) fn rename_space(
        &mut self,
        id: crate::spaces::SpaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // ponytail: fixed top-left anchor, no trigger position outside a click.
        self.open_space_picker(
            gpui::point(px(12.0), px(44.0)),
            SpacePickerMode::List,
            window,
            cx,
        );
        self.begin_space_rename(id, window, cx);
    }

    pub(crate) fn open_space_picker(
        &mut self,
        anchor: gpui::Point<gpui::Pixels>,
        mode: SpacePickerMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spaces_ui
            .picker
            .open(SpacePickerState { anchor, mode });
        if mode == SpacePickerMode::List {
            window.focus(&self.spaces_ui.picker_focus);
        }
        self.close_new_tab_menu(cx);
        self.close_tab_menu(cx);
        self.refresh_parked_tabs(cx);
        self.set_space_picker_mode(mode, window, cx);
    }

    pub(crate) fn open_space_actions_from_keyboard(
        &mut self,
        id: crate::spaces::SpaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = self
            .spaces_ui
            .picker
            .mounted()
            .map_or_else(|| window.mouse_position(), |(state, _)| state.anchor);
        self.spaces_ui.actions_menu.open((id, anchor));
        window.focus(&self.spaces_ui.menu_focus);
        cx.notify();
    }

    pub(crate) fn toggle_space_picker_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((state, _)) = self.spaces_ui.picker.mounted() else {
            return;
        };
        let mut state = *state;
        state.mode = match state.mode {
            SpacePickerMode::List => SpacePickerMode::New,
            SpacePickerMode::New => SpacePickerMode::List,
        };
        self.spaces_ui.picker.open(state);
        self.set_space_picker_mode(state.mode, window, cx);
    }

    fn set_space_picker_mode(
        &mut self,
        mode: SpacePickerMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == SpacePickerMode::New {
            self.spaces_ui.new_space_search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn space_picker_mode(&self) -> Option<SpacePickerMode> {
        self.spaces_ui.picker.mounted().map(|(state, _)| state.mode)
    }

    /// Palette rows of the Spaces pickers: each Space with its tab and
    /// participant counts (U-05).
    pub fn space_rows(&self, cx: &App) -> Vec<crate::command_provider::SpaceRow> {
        let tabs = self.tabs.read(cx);
        let spaces = self.spaces.read(cx);
        let active = spaces.active_id();
        spaces
            .spaces()
            .iter()
            .map(|space| crate::command_provider::SpaceRow {
                id: space.id,
                public_id: crate::command_exec::space_public(space.shared_id),
                name: space.name.clone(),
                loaded: space.loaded,
                active: space.id == active,
                tabs: if space.loaded {
                    tabs.tabs_in_space(space.id).len()
                } else {
                    space.shared_tab_count as usize
                },
                participants: space.participants,
                joinable: !space.loaded,
            })
            .collect()
    }

    /// `Space: Join`: the explicit join of an unjoined Space.
    pub(crate) fn join_space(&mut self, id: crate::spaces::SpaceId, cx: &mut Context<Self>) {
        self.switch_space(id, cx);
    }

    /// One space's header row: collapse chevron, name (or the inline rename
    /// field), the tab count and a hover-only "..." button. Shared by the
    /// Spaces popover and the Tabs sidebar, so both presentations
    /// stay identical. Clicking the row or chevron toggles collapse; selecting
    /// one of its tabs switches spaces; "..." opens the space's actions menu.
    pub(crate) fn render_space_header(
        &mut self,
        space: &Space,
        tab_count: usize,
        highlight_active: bool,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let compact = sidebar && self.pane_style(cx).0 == PaneLayoutStyle::Compact;
        let id = space.id;
        let active = self.spaces.read(cx).active_id() == id && highlight_active;
        let collapsed = self.spaces_ui.collapsed.contains(&id);
        let visible_tab_count = if space.loaded {
            tab_count
        } else {
            space.shared_tab_count as usize
        };

        let name_slot: gpui::AnyElement = match self.spaces_ui.rename.filter(|rid| *rid == id) {
            Some(_) => div()
                .id(("space-rename", id))
                .on_key_down(cx.listener(Self::on_rename_key))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .flex_1()
                .min_w_0()
                .h(px(22.0))
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(c.ring)
                .flex()
                .items_center()
                .child(labonair_ui_kit::text_input(&self.rename_input, c))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(space.name.clone())
                .into_any_element(),
        };

        let chevron = div()
            .id(("space-collapse", id))
            .flex_none()
            .on_click(cx.listener(move |this, _, _w, cx| {
                cx.stop_propagation();
                if !this.spaces_ui.collapsed.remove(&id) {
                    this.spaces_ui.collapsed.insert(id);
                }
                cx.notify();
            }))
            .child(space_chevron(c, collapsed, sidebar));

        let more = space_more_button(("space-more", id), c).on_click(cx.listener(
            move |this, ev: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                this.spaces_ui.actions_menu.open((id, ev.position()));
                window.focus(&this.spaces_ui.menu_focus);
                cx.notify();
            },
        ));

        let trailing = div()
            .flex()
            .items_center()
            .gap_1()
            .when(!space.loaded, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(labonair_ui_kit::ui_text(
                            cx,
                            if sidebar { 11.0 } else { 10.0 },
                        ))
                        .text_color(c.accent)
                        .child("Join"),
                )
            })
            .when(space.loaded && space.participants > 1, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(labonair_ui_kit::ui_text(
                            cx,
                            if sidebar { 11.0 } else { 10.0 },
                        ))
                        .text_color(c.muted)
                        .child(format!("{} open", space.participants)),
                )
            })
            .child(space_tab_count(c, visible_tab_count, sidebar, cx))
            .child(more);

        let cx_open_menu = cx.listener(
            move |this, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                if ev.keystroke.key == "right" {
                    this.open_space_actions_from_keyboard(id, window, cx);
                    cx.stop_propagation();
                }
            },
        );
        ListItem::new(("space-header", id), c)
            .focusable()
            .selected(active)
            .child(chevron)
            .child(name_slot)
            .trailing(trailing)
            .on_click(cx.listener(move |this, _, _w, cx| {
                if !this.spaces_ui.collapsed.remove(&id) {
                    this.spaces_ui.collapsed.insert(id);
                }
                cx.notify();
            }))
            .extra(move |row| {
                style_space_header(row, c, sidebar, compact).on_key_down(cx_open_menu)
            })
    }

    /// Rows for the saved tabs of a Space this window has not joined; clicking
    /// one joins the Space and activates that tab. Empty for loaded Spaces,
    /// whose live tabs the caller renders itself.
    pub(crate) fn render_parked_tabs(
        &mut self,
        space: &Space,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        if space.loaded {
            return Vec::new();
        }
        let c = Palette::from_theme(self.theme.read(cx));
        let space_id = space.id;
        space
            .parked_tabs
            .iter()
            .enumerate()
            .map(|(idx, tab)| {
                let tab_id = tab.shared_id;
                let icons = tab
                    .panes
                    .iter()
                    .map(|pane| crate::tab_strip::unloaded_tab_icon(pane.kind, pane.ssh, cx))
                    .collect::<Vec<_>>();
                ListItem::new(
                    SharedString::from(format!("parked-tab-{space_id}-{idx}")),
                    c,
                )
                .focusable()
                .leading(labonair_ui_kit::tab_icon_stack(&icons, c))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(tab.label.clone())),
                )
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.close_space_picker(cx);
                    this.pending_shared_tab = Some(tab_id);
                    let public = this
                        .spaces
                        .read(cx)
                        .get(space_id)
                        .map(|space| crate::command_exec::space_public(space.shared_id));
                    if let Some(space) = public {
                        labonair_commands::dispatch_user(
                            cx,
                            crate::command_ids::SPACE_SWITCH,
                            json!({"space": space}),
                        );
                    }
                }))
                .extra(move |row| {
                    let row = if sidebar {
                        row
                    } else {
                        row.pl(px(NESTED_INDENT))
                    };
                    row.text_color(c.muted)
                })
                .into_any_element()
            })
            .collect()
    }

    /// The collapsible "Recent Projects" section shared by the Spaces
    /// popover and the Tabs sidebar footer: project folders previously
    /// opened via a Space, independent of which Spaces are open right now —
    /// so a closed Space's project is still one click away. Renders nothing
    /// when the list is empty.
    pub(crate) fn render_recent_projects_section(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let c = Palette::from_theme(self.theme.read(cx));
        let entries = self.spaces_ui.recent_projects.entries().to_vec();
        if entries.is_empty() {
            return Vec::new();
        }
        let open = self.spaces_ui.recent_projects_open;

        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        rows.push(
            div()
                .id("recent-projects-header")
                .flex()
                .items_center()
                .gap_1()
                .w_full()
                .pl_2()
                .rounded(px(c.radius.md))
                .cursor_pointer()
                .hover(|s| s.bg(c.accent))
                .tab_index(0)
                .focus(move |s| s.bg(c.sunken))
                .on_key_down(|event, window, cx| match event.keystroke.key.as_str() {
                    "down" => {
                        window.focus_next();
                        cx.stop_propagation();
                    }
                    "up" => {
                        window.focus_prev();
                        cx.stop_propagation();
                    }
                    "enter" | "space" => cx.stop_propagation(),
                    _ => {}
                })
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.spaces_ui.recent_projects_open = !this.spaces_ui.recent_projects_open;
                    cx.notify();
                }))
                .child(
                    if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }
                    .svg(c.muted)
                    .size(px(13.0)),
                )
                .child(list_header("Recent Projects", c.muted))
                .into_any_element(),
        );
        if open {
            for (idx, entry) in entries.iter().enumerate() {
                let root = entry.root.clone();
                let remove_root = entry.root.clone();
                let name = SharedString::from(entry.name.clone());
                let remove = icon_button_builder(("recent-remove", idx), c, IconName::Close)
                    .size(ButtonSize::IconXs)
                    .shape(IconButtonShape::Square)
                    .tooltip("Remove from recent")
                    .render()
                    .invisible()
                    .tab_index(-1)
                    .group_hover("recent-project-row", |s| s.visible())
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.spaces_ui.recent_projects.remove(&remove_root);
                        recent_projects::save(
                            &crate::WorkspaceDirs::data(cx),
                            &this.spaces_ui.recent_projects,
                        );
                        cx.notify();
                    }));
                rows.push(
                    ListItem::new(("recent-project", idx), c)
                        .focusable()
                        .icon(IconName::FolderOpen)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        )
                        .trailing(remove)
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.close_space_picker(cx);
                            dispatch_recent_project(root.clone(), cx);
                        }))
                        .extra(move |row| {
                            row.group("recent-project-row")
                                .pl(px(NESTED_INDENT))
                                .text_color(c.muted)
                        })
                        .into_any_element(),
                );
            }
        }
        rows
    }

    /// "New space" and "Open Local Folder" as list rows; `close` dismisses the
    /// surface the rows live in.
    fn space_footer_rows(&mut self, c: Palette, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        vec![
            ListItem::new("spaces-new-footer", c)
                .focusable()
                .icon(IconName::PlusBold)
                .child("New space")
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.close_space_picker(cx);
                    labonair_commands::dispatch_user(cx, crate::command_ids::SPACE_NEW, json!({}));
                }))
                .into_any_element(),
            ListItem::new("spaces-new-project-footer", c)
                .focusable()
                .icon(IconName::FolderOpen)
                .child("Open Local Folder")
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.close_space_picker(cx);
                    this.request_new_project_space(cx);
                }))
                .into_any_element(),
        ]
    }

    fn picker_header(
        &mut self,
        mode: SpacePickerMode,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (title, icon, tooltip) = match mode {
            SpacePickerMode::List => ("Spaces", IconName::PlusBold, "New space"),
            SpacePickerMode::New => ("New Space", IconName::ListTodo, "Show spaces"),
        };
        let toggle = icon_button_builder("space-picker-toggle", c, icon)
            .size(ButtonSize::IconXs)
            .shape(IconButtonShape::Square)
            .tooltip(tooltip)
            .render()
            .tab_index(1)
            .on_key_down(|event, window, cx| match event.keystroke.key.as_str() {
                "down" => {
                    window.focus_next();
                    cx.stop_propagation();
                }
                "up" => {
                    window.focus_prev();
                    cx.stop_propagation();
                }
                _ => {}
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_space_picker_mode(window, cx);
            }));
        div()
            .flex()
            .items_center()
            .justify_between()
            .pr_1()
            .child(list_header(title, c.muted))
            .child(toggle)
    }

    pub(crate) fn render_space_picker(
        &mut self,
        state: SpacePickerState,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let view = cx.entity();
        let content = match state.mode {
            SpacePickerMode::List => div()
                .track_focus(&self.spaces_ui.picker_focus)
                .on_key_down(|event, window, cx| match event.keystroke.key.as_str() {
                    "down" | "enter" => {
                        window.focus_next();
                        cx.stop_propagation();
                    }
                    "up" => {
                        window.focus_prev();
                        cx.stop_propagation();
                    }
                    _ => {}
                })
                .child(self.render_spaces_content(c, cx))
                .into_any_element(),
            SpacePickerMode::New => self.render_new_space_content(c, cx),
        };
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                if this.spaces_ui.actions_menu.mounted().is_none() {
                    this.close_space_picker(cx);
                }
            });
        };
        popover_with_exit(
            state.anchor,
            px(POPOVER_WIDTH),
            c,
            closing,
            dismiss,
            content,
        )
    }

    fn render_new_space_content(&mut self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let matches = self.spaces_ui.filtered_recent(&self.spaces, cx);
        let query = self
            .spaces_ui
            .new_space_search
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let summaries = self.server_workspace.read(cx).spaces().to_vec();
        let mut recent_spaces = self
            .spaces
            .read(cx)
            .spaces()
            .iter()
            .filter(|space| !space.loaded)
            .filter_map(|space| {
                let summary = summaries
                    .iter()
                    .find(|summary| summary.id == space.shared_id)?;
                let path_matches = space
                    .identity
                    .project_root()
                    .is_some_and(|path| path.to_string_lossy().to_lowercase().contains(&query));
                (query.is_empty() || space.name.to_lowercase().contains(&query) || path_matches)
                    .then(|| (summary.last_used_sequence, space.clone()))
            })
            .collect::<Vec<_>>();
        recent_spaces.sort_by_key(|(sequence, _)| std::cmp::Reverse(*sequence));

        let mut rows: Vec<gpui::AnyElement> = Vec::new();

        rows.push(
            div()
                .id("new-space-search")
                .on_key_down(cx.listener(Self::on_new_space_search_key))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .mb_1()
                .child(labonair_ui_kit::search_field(
                    "new-space-search-field",
                    c,
                    true,
                    labonair_ui_kit::search_input(&self.spaces_ui.new_space_search, c),
                    None,
                ))
                .into_any_element(),
        );

        for (index, (_, space)) in recent_spaces.iter().enumerate() {
            let public = crate::command_exec::space_public(space.shared_id);
            rows.push(
                ListItem::new(("new-space-shared", index), c)
                    .focusable()
                    .icon(IconName::Box)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(space.name.clone())),
                    )
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.close_space_picker(cx);
                        labonair_commands::dispatch_user(
                            cx,
                            crate::command_ids::SPACE_JOIN,
                            json!({"space": public}),
                        );
                    }))
                    .into_any_element(),
            );
        }

        if matches.is_empty() && recent_spaces.is_empty() {
            rows.push(
                div()
                    .px_2()
                    .py_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 13.0))
                    .text_color(c.muted)
                    .child(
                        if self.spaces_ui.recent_projects.entries().is_empty()
                            && self.spaces.read(cx).spaces().len() <= 1
                        {
                            "No recent projects or spaces"
                        } else {
                            "No matches"
                        },
                    )
                    .into_any_element(),
            );
        } else {
            for (idx, entry) in matches.iter().enumerate() {
                let root = entry.root.clone();
                let name = SharedString::from(entry.name.clone());
                rows.push(
                    ListItem::new(("new-space-recent", idx), c)
                        .focusable()
                        .icon(IconName::FolderOpen)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        )
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.close_space_picker(cx);
                            dispatch_recent_project(root.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
        }

        let footer = self.space_footer_rows(c, cx);
        div()
            .flex()
            .flex_col()
            .max_h(px(POPOVER_MAX_HEIGHT))
            .p_1()
            .child(self.picker_header(SpacePickerMode::New, c, cx))
            .child(divider(Axis::Horizontal, c.line_subtle).my_1())
            .child(
                div()
                    .id("new-space-menu-list")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_shrink()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(divider(Axis::Horizontal, c.line_subtle).my_1())
            .children(footer)
            .into_any_element()
    }

    /// The Spaces popover: a collapsible switcher for every open Space, each
    /// listing its tabs; the compact presentation of what the Tabs sidebar
    /// shows expanded (`render_tab_list_vertical`).
    fn render_spaces_content(&mut self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let spaces = self.spaces.read(cx).spaces().to_vec();
        let tabs = self.tabs.read(cx).tabs().to_vec();
        let active_tab = self.tabs.read(cx).active_id();
        let active_space = self.spaces.read(cx).active_id();
        let header = self.picker_header(SpacePickerMode::List, c, cx);

        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for space in &spaces {
            let count = tabs.iter().filter(|t| t.space_id == space.id).count();
            rows.push(
                self.render_space_header(space, count, true, false, cx)
                    .into_any_element(),
            );
            if self.spaces_ui.collapsed.contains(&space.id) {
                continue;
            }
            rows.extend(self.render_parked_tabs(space, false, cx));
            for tab in tabs.iter().filter(|t| t.space_id == space.id) {
                let tab_id = tab.id;
                let space_id = space.id;
                let current = tab_id == active_tab && space_id == active_space;
                let display = crate::tab_strip::tab_display(tab, self, cx);
                rows.push(
                    ListItem::new(("space-tab", tab_id), c)
                        .focusable()
                        .leading(labonair_ui_kit::tab_icon_stack(&display.icons, c))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(display.label),
                        )
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.close_space_picker(cx);
                            let Some(tab) = this.tabs.read(cx).get(tab_id).map(|tab| tab.shared_id)
                            else {
                                return;
                            };
                            labonair_commands::dispatch_user(
                                cx,
                                crate::command_ids::TAB_SELECT,
                                json!({"id": crate::command_exec::tab_public(tab)}),
                            );
                        }))
                        .extra(move |row| {
                            row.pl(px(NESTED_INDENT)).text_color(if current {
                                c.fg
                            } else {
                                c.muted
                            })
                        })
                        .into_any_element(),
                );
            }
        }
        rows.extend(self.render_recent_projects_section(cx));

        div()
            .flex()
            .flex_col()
            .max_h(px(POPOVER_MAX_HEIGHT))
            .p_1()
            .child(header)
            .child(divider(Axis::Horizontal, c.line_subtle).my_1())
            .child(
                div()
                    .id("spaces-popover-list")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_shrink()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }

    fn space_reorder_items(
        &self,
        id: crate::spaces::SpaceId,
        view: gpui::Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Vec<MenuItem> {
        let spaces = self.spaces.read(cx);
        let Some(index) = spaces.spaces().iter().position(|space| space.id == id) else {
            return Vec::new();
        };
        let Some(public) = spaces
            .get(id)
            .map(|space| crate::command_exec::space_public(space.shared_id))
        else {
            return Vec::new();
        };
        let mut items = Vec::new();
        if index > 0 {
            let v = view.clone();
            let public = public.clone();
            items.push(
                MenuItem::new("space-move-up", "Move up")
                    .icon(IconName::ChevronUp)
                    .on_click(move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_space_actions_menu(cx);
                            dispatch_space_action(
                                this,
                                id,
                                crate::command_ids::SPACE_REORDER,
                                json!({"space": public, "index": index - 1}),
                                cx,
                            );
                        })
                    }),
            );
        }
        if index + 1 < spaces.len() {
            items.push(
                MenuItem::new("space-move-down", "Move down")
                    .icon(IconName::ChevronDown)
                    .on_click(move |_, _w, cx| {
                        view.update(cx, |this, cx| {
                            this.close_space_actions_menu(cx);
                            dispatch_space_action(
                                this,
                                id,
                                crate::command_ids::SPACE_REORDER,
                                json!({"space": public, "index": index + 1}),
                                cx,
                            );
                        })
                    }),
            );
        }
        items
    }

    fn remove_space_item(id: crate::spaces::SpaceId, view: gpui::Entity<Workspace>) -> MenuItem {
        MenuItem::new("space-close", "Remove Space").on_click(move |_, _w, cx| {
            view.update(cx, |this, cx| {
                this.close_space_actions_menu(cx);
                this.close_space_picker(cx);
                dispatch_space_action(this, id, crate::command_ids::SPACE_CLOSE, json!({}), cx);
            })
        })
    }

    /// The per-space "..." menu: create, rename, reorder and remove a Space.
    pub(crate) fn render_space_actions_menu(
        &mut self,
        id: crate::spaces::SpaceId,
        anchor: gpui::Point<gpui::Pixels>,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let view = cx.entity();
        let loaded = self
            .spaces
            .read(cx)
            .get(id)
            .is_some_and(|space| space.loaded);
        if !loaded {
            let mut items =
                vec![MenuItem::new("space-join", "Join shared Space")
                    .icon(IconName::FolderOpen)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_space_actions_menu(cx);
                                this.close_space_picker(cx);
                                let Some(space) = this.spaces.read(cx).get(id).map(|space| {
                                    crate::command_exec::space_public(space.shared_id)
                                }) else {
                                    return;
                                };
                                labonair_commands::dispatch_user(
                                    cx,
                                    crate::command_ids::SPACE_JOIN,
                                    json!({"space": space}),
                                );
                            })
                        }
                    })];
            items.push(
                MenuItem::new("space-rename", "Rename")
                    .icon(IconName::Pencil)
                    .on_click({
                        let v = view.clone();
                        move |_, _w, cx| {
                            v.update(cx, |this, cx| {
                                this.close_space_actions_menu(cx);
                                this.close_space_picker(cx);
                                this.request_shared_space_rename(id, cx);
                            })
                        }
                    }),
            );
            items.extend(self.space_reorder_items(id, view.clone(), cx));
            if items.len() > 2 {
                items.push(MenuItem::separator());
            }
            items.push(Self::remove_space_item(id, view.clone()));
            let dismiss = move |_w: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.close_space_actions_menu(cx));
            };
            return context_menu_with_focus(
                anchor,
                c,
                closing,
                Some(&self.spaces_ui.menu_focus),
                dismiss,
                items,
            );
        }
        let mut items = vec![
            MenuItem::new("space-new-tab", "New Tab")
                .icon(IconName::PlusBold)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_space_actions_menu(cx);
                            dispatch_space_action(
                                this,
                                id,
                                crate::command_ids::SPACE_SWITCH,
                                this.spaces.read(cx).get(id).map_or_else(
                                    || json!({}),
                                    |space| json!({"space": crate::command_exec::space_public(space.shared_id)}),
                                ),
                                cx,
                            );
                            this.close_space_picker(cx);
                            this.open_new_tab_menu(anchor, cx);
                        })
                    }
                }),
            MenuItem::new("space-rename", "Rename")
                .icon(IconName::Pencil)
                .on_click({
                    let v = view.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.close_space_actions_menu(cx);
                            dispatch_space_action(
                                this,
                                id,
                                crate::command_ids::SPACE_RENAME,
                                json!({}),
                                cx,
                            );
                        })
                    }
                }),
        ];
        items.push(MenuItem::separator());
        items.extend(self.space_reorder_items(id, view.clone(), cx));
        items.push(MenuItem::separator());
        items.push(Self::remove_space_item(id, view.clone()));
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| this.close_space_actions_menu(cx));
        };
        context_menu_with_focus(
            anchor,
            c,
            closing,
            Some(&self.spaces_ui.menu_focus),
            dismiss,
            items,
        )
    }
}

pub(crate) fn dispatch_recent_project(root: std::path::PathBuf, cx: &mut gpui::App) {
    labonair_commands::dispatch_user(
        cx,
        crate::command_ids::OPEN_RECENT_PROJECT,
        json!({"path": root.to_string_lossy()}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandTarget};

    use crate::command_test_support::run;
    use crate::test_fixture::Fixture;

    #[gpui::test]
    fn space_switch_click_dispatches_space_switch(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        crate::command_test_support::install(&fixture, cx, &[], &[]);
        let (target_id, target_public) = fixture.workspace.read_with(cx, |workspace, cx| {
            let spaces = workspace.spaces.read(cx);
            let target = &spaces.spaces()[0];
            (
                target.id,
                crate::command_exec::space_public(target.shared_id),
            )
        });
        run(
            cx,
            crate::command_ids::SPACE_NEW,
            json!({}),
            Actor::User,
            CommandTarget::default(),
        )
        .unwrap();
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_space_action(
                workspace,
                target_id,
                crate::command_ids::SPACE_SWITCH,
                json!({"space": target_public}),
                cx,
            );
        });
        fixture.wait(cx, "the Space switch command", |workspace, cx| {
            workspace.spaces.read(cx).active_id() == target_id
        });
    }

    #[gpui::test]
    fn recent_project_click_dispatches_open_recent_project(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        crate::command_test_support::install(&fixture, cx, &[], &[]);
        cx.cx.update(|app| {
            app.set_global(labonair_settings::SettingsStore::new(
                fixture.dirs.config.join("settings.json"),
            ));
        });
        let root = std::env::temp_dir().join(format!("labonair-recent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("create recent project directory");
        fixture.workspace.update(cx, |workspace, _| {
            workspace.spaces_ui.recent_projects.record(root.clone());
        });
        cx.cx
            .update(|app| dispatch_recent_project(root.clone(), app));
        fixture.wait(cx, "the recent project command", |workspace, cx| {
            workspace
                .spaces
                .read(cx)
                .active()
                .is_some_and(|space| space.identity.project_root() == Some(root.as_path()))
        });
        std::fs::remove_dir_all(root).expect("remove recent project directory");
    }
}
