// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane entries of the tab context menu.
//!
//! The entries act on the focused pane of the right-clicked tab and run the
//! same code as the `pane::*` commands (`SplitRight`, `SplitDown`,
//! `MoveToNewTab`, `CloseOthers`), so there is one implementation and one set
//! of command ids; their key hints come from the live keymap.

use gpui::{App, Entity};
use labonair_command_palette_core::KeybindDisplay;
use labonair_commands_core::CommandId;
use labonair_ui_kit::{IconName, MenuItem};

use crate::Workspace;
use serde_json::json;

impl Workspace {
    /// Split Right / Split Down / Move Pane to New Tab / Close Other Panes
    /// for tab `tab`. Splits are disabled for pane kinds that cannot split
    /// (with the reason as detail); the other two need a group.
    pub(crate) fn pane_menu_items(
        &self,
        tab: u64,
        view: &Entity<Workspace>,
        cx: &App,
    ) -> Vec<MenuItem> {
        let pane = self.focused_pane(tab);
        let kind = self.pane_kind(pane, cx);
        let count = self.tab_pane_ids(tab).len();
        let keys = |command: CommandId, fallback: &str| {
            cx.try_global::<KeybindDisplay>()
                .map(|g| g.keys_for(command, Some(fallback)))
                .unwrap_or_default()
        };
        let split_reason = format!("{} cannot be split", kind.label());

        let split = |id: &'static str,
                     label: &'static str,
                     icon: IconName,
                     command: CommandId,
                     fallback: &str| {
            let mut item = MenuItem::new(id, label)
                .icon(icon)
                .keybind(keys(command, fallback))
                .disabled(!kind.can_split())
                .on_click({
                    let view = view.clone();
                    move |_, _window, cx| {
                        view.update(cx, |this, cx| {
                            this.close_tab_menu(cx);
                            crate::pane_actions::dispatch_pane_action(
                                this,
                                pane,
                                command,
                                json!({"focus": true}),
                                cx,
                            );
                        })
                    }
                });
            if !kind.can_split() {
                item = item.detail(split_reason.clone());
            }
            item
        };

        let lone = "Only one pane";
        let mut move_to_tab = MenuItem::new("pane-to-tab", "Move Pane to New Tab")
            .icon(IconName::ArrowUpRight)
            .disabled(count < 2)
            .on_click({
                let view = view.clone();
                move |_, _window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_tab_menu(cx);
                        crate::pane_actions::dispatch_pane_action(
                            this,
                            pane,
                            crate::command_ids::PANE_MOVE_TO_NEW_TAB,
                            json!({}),
                            cx,
                        );
                    })
                }
            });
        let mut close_others = MenuItem::new("pane-close-others", "Close Other Panes")
            .disabled(count < 2)
            .on_click({
                let view = view.clone();
                move |_, _window, cx| {
                    view.update(cx, |this, cx| {
                        this.close_tab_menu(cx);
                        crate::pane_actions::dispatch_pane_action(
                            this,
                            pane,
                            crate::command_ids::PANE_CLOSE_OTHERS,
                            json!({}),
                            cx,
                        );
                    })
                }
            });
        if count < 2 {
            move_to_tab = move_to_tab.detail(lone);
            close_others = close_others.detail(lone);
        }
        let split_prefix = if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        };
        let split_right_fallback = format!("{split_prefix} l");
        let split_down_fallback = format!("{split_prefix} j");

        vec![
            split(
                "pane-split-right",
                "Split Right",
                IconName::SplitRight,
                crate::command_ids::PANE_SPLIT_RIGHT,
                &split_right_fallback,
            ),
            split(
                "pane-split-down",
                "Split Down",
                IconName::SplitDown,
                crate::command_ids::PANE_SPLIT_DOWN,
                &split_down_fallback,
            ),
            move_to_tab,
            close_others,
        ]
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::CommandId;
    use serde_json::Value;

    use super::*;
    use crate::command_test_support::{focused_pane, install, open_terminal, pane_count};
    use crate::test_fixture::Fixture;

    fn dispatch_menu_action(
        workspace: &mut Workspace,
        pane: crate::pane::PaneId,
        command: CommandId,
        args: Value,
        cx: &mut gpui::App,
    ) {
        crate::pane_actions::dispatch_pane_action(workspace, pane, command, args, cx);
    }

    #[gpui::test]
    fn pane_menu_split_right_dispatches_pane_split_right(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let pane = focused_pane(&fixture, cx);
        fixture.wait(cx, "the stored pane", |workspace, cx| {
            let tab = workspace.tabs.read(cx).active_id();
            workspace.server_tab_id(tab, cx).is_some() && workspace.stored_pane(tab, pane).is_some()
        });
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_menu_action(
                workspace,
                pane,
                crate::command_ids::PANE_SPLIT_RIGHT,
                json!({"focus": true}),
                cx,
            );
        });
        fixture.wait(cx, "the pane split command", |workspace, cx| {
            workspace.pane_candidates(cx).len() == 2
        });
        assert_eq!(pane_count(&fixture, cx), 2);
        assert_ne!(focused_pane(&fixture, cx), pane);
    }
}
