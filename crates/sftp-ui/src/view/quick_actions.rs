// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The configurable toolbar buttons of a pane (`sftpQuickActions`).

use super::pane::EditKind;
use super::pane_view::PaneColors;
use super::*;
use labonair_ui_kit::{icon_button_builder, ButtonSize};

fn icon(action: SftpQuickAction, show_hidden: bool) -> IconName {
    match action {
        SftpQuickAction::EditPath => IconName::Pencil,
        SftpQuickAction::Search => IconName::MagnifyingGlass,
        SftpQuickAction::NewFolder => IconName::Folder,
        SftpQuickAction::NewFile => IconName::File,
        SftpQuickAction::Refresh => IconName::RotateCw,
        SftpQuickAction::ToggleHidden if show_hidden => IconName::Eye,
        SftpQuickAction::ToggleHidden => IconName::EyeOff,
        SftpQuickAction::Terminal => IconName::Terminal,
    }
}

impl SftpView {
    pub(crate) fn start_path_edit(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        pane.path_buffer = pane.path.clone();
        pane.path_editing = true;
        window.focus(&self.edit_focus);
        cx.notify();
    }

    pub(crate) fn open_terminal(&mut self, side: Side, cwd: String, cx: &mut Context<Self>) {
        match side {
            Side::Remote => {
                let id = self.commands.new_ssh;
                let args = json!({ "host": self.host_id.clone(), "cwd": cwd });
                (self.commands.dispatch_app)(id, args, cx);
            }
            Side::Local => {
                let id = self.commands.new_terminal;
                (self.commands.dispatch_app)(id, json!({ "cwd": cwd }), cx);
            }
        }
    }

    fn run_quick_action(
        &mut self,
        side: Side,
        action: SftpQuickAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_active_pane(side, cx);
        match action {
            SftpQuickAction::EditPath => self.start_path_edit(side, window, cx),
            SftpQuickAction::Search => {
                self.toggle_search(side, cx);
                if self.pane(side).search_open {
                    window.focus(&self.edit_focus);
                }
            }
            SftpQuickAction::NewFolder => self.start_edit(side, EditKind::NewDir, cx),
            SftpQuickAction::NewFile => self.start_edit(side, EditKind::NewFile, cx),
            SftpQuickAction::Refresh => {
                self.dispatch_sftp_command(command_provider::REFRESH, Value::Null, cx)
            }
            SftpQuickAction::ToggleHidden => self.toggle_hidden(side, cx),
            SftpQuickAction::Terminal => {
                let cwd = self.pane(side).path.clone();
                self.open_terminal(side, cwd, cx);
            }
        }
    }

    /// The configured buttons of `side`'s toolbar, in order.
    pub(super) fn quick_action_buttons(
        &self,
        side: Side,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let pane = match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        self.quick_actions
            .iter()
            .map(|&action| {
                let selected = match action {
                    SftpQuickAction::Search => pane.search_open,
                    SftpQuickAction::ToggleHidden => pane.show_hidden,
                    _ => false,
                };
                icon_button_builder(
                    SharedString::from(format!("sftp-{}-{}", side_key(side), action.token())),
                    c.palette,
                    icon(action, pane.show_hidden),
                )
                .size(ButtonSize::IconXs)
                .tooltip(action.label())
                .selected(selected)
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_quick_action(side, action, window, cx)
                }))
                .into_any_element()
            })
            .collect()
    }
}
