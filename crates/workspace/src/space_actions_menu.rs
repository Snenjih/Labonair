// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The per-space "..." menu and the command dispatch behind its rows.

use gpui::{App, Context, Window};
use labonair_commands_core::{CommandId, CommandTarget};
use labonair_ui_kit::{context_menu_with_focus, IconName, MenuItem, Palette};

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

impl Workspace {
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
