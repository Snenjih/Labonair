// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Helpers of the tests that run commands through `Commands` on a real
//! workspace with a scripted SSH host policy.

#![allow(
    clippy::unwrap_used,
    reason = "test code: a panic is the failure signal"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::VisualTestContext;
use labonair_commands::test_support::FakeHostAccess;
use labonair_commands::{CommandServices, Commands};
use labonair_commands_core::{Actor, CommandId, CommandResult, CommandTarget, HostAccess};
use serde_json::Value;

use crate::pane::{PaneId, SplitDirection};
use crate::test_fixture::Fixture;
use crate::WorkspaceTargets;

pub(crate) fn install(
    fixture: &Fixture,
    cx: &mut VisualTestContext,
    known: &[&str],
    blocked: &[&str],
) {
    install_with_picker(fixture, cx, known, blocked, Rc::new(|_, _, _| {}));
}

pub(crate) fn install_with_picker(
    fixture: &Fixture,
    cx: &mut VisualTestContext,
    known: &[&str],
    blocked: &[&str],
    host_picker: crate::command_provider::HostPicker,
) {
    let window = cx.update(|window, _| window.window_handle());
    let access = HostAccess::restricted(
        known.iter().map(|host| (*host).to_owned()),
        blocked.iter().map(|host| (*host).to_owned()),
    );
    let workspace = fixture.workspace.clone();
    cx.cx.update(|app| {
        let mut commands = Commands::default();
        crate::register_commands(&mut commands, &workspace).unwrap();
        crate::command_provider::register_forwards_commands(&mut commands, &workspace).unwrap();
        labonair_terminal::command_provider::register_commands(
            &mut commands,
            crate::command_provider::terminal_host(&workspace),
            crate::command_provider::terminal_app_host(&workspace),
        )
        .unwrap();
        crate::command_provider::register_host_commands(&mut commands, &workspace, host_picker)
            .unwrap();
        app.set_global(commands);
        app.set_global(CommandServices {
            resolver: Some(Rc::new(WorkspaceTargets::new(&workspace))),
            host_access: Some(FakeHostAccess::new(Ok(access))),
            error_sink: None,
            main_window: Some(window),
            confirmation_presenter: None,
        });
    });
}

pub(crate) fn set_known_hosts(fixture: &Fixture, cx: &mut VisualTestContext, hosts: &[&str]) {
    let hosts = hosts
        .iter()
        .map(|host| (*host).to_owned())
        .collect::<Vec<_>>();
    fixture.workspace.update(cx, |workspace, _| {
        workspace.host_view.host_ids = Rc::new(move |_| hosts.clone());
    });
}

/// The answer of a command that has been started and may still be waiting.
pub(crate) type Answer = Rc<RefCell<Option<CommandResult>>>;

pub(crate) fn start(
    cx: &mut VisualTestContext,
    id: CommandId,
    args: Value,
    actor: Actor,
    target: CommandTarget,
) -> Answer {
    let answer = Rc::new(RefCell::new(None));
    let slot = answer.clone();
    cx.cx.update(|app| {
        let task = labonair_commands::dispatch(app, id, args, actor, target);
        app.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
            .detach();
    });
    answer
}

pub(crate) fn run(
    cx: &mut VisualTestContext,
    id: CommandId,
    args: Value,
    actor: Actor,
    target: CommandTarget,
) -> CommandResult {
    let answer = start(cx, id, args, actor, target);
    let begun = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(result) = answer.borrow_mut().take() {
            return result;
        }
        assert!(begun.elapsed() < Duration::from_secs(30), "no answer");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) fn open_terminal(fixture: &Fixture, cx: &mut VisualTestContext) {
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.new_terminal_tab(window, cx));
    fixture.wait(cx, "the terminal tab", |ws, _| {
        ws.panes.terminals().count() == 1
    });
}

pub(crate) fn open_ssh(fixture: &Fixture, cx: &mut VisualTestContext, host: &str) {
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab(host.to_owned(), window, cx)
    });
    fixture.wait(cx, "the ssh pane", |ws, _| {
        ws.panes.ssh_links().count() == 1
    });
}

pub(crate) fn pane_count(fixture: &Fixture, cx: &mut VisualTestContext) -> usize {
    fixture
        .workspace
        .read_with(cx, |ws, cx| ws.pane_candidates(cx).len())
}

pub(crate) fn focused_pane(fixture: &Fixture, cx: &mut VisualTestContext) -> PaneId {
    fixture
        .workspace
        .read_with(cx, |ws, cx| ws.active_pane(cx).unwrap().1)
}

pub(crate) fn public_id(fixture: &Fixture, cx: &mut VisualTestContext, pane: PaneId) -> String {
    fixture
        .workspace
        .update(cx, |ws, _| ws.public_pane_id(pane))
}

pub(crate) fn on_pane(id: &str) -> CommandTarget {
    CommandTarget {
        pane: Some(id.to_owned()),
        ..CommandTarget::default()
    }
}

/// A tab with two terminals: the focused pane and the other one.
pub(crate) fn two_panes(fixture: &Fixture, cx: &mut VisualTestContext) -> (PaneId, PaneId) {
    open_terminal(fixture, cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.split_focused(SplitDirection::Right, window, cx)
    });
    fixture.wait(cx, "the second pane", |ws, _| {
        ws.panes.terminals().count() == 2
    });
    let focused = focused_pane(fixture, cx);
    let other = fixture.workspace.read_with(cx, |ws, cx| {
        ws.pane_candidates(cx)
            .into_iter()
            .map(|candidate| candidate.pane)
            .find(|pane| *pane != focused)
            .unwrap()
    });
    (focused, other)
}

/// Open one more terminal tab and wait until `total` terminals exist.
pub(crate) fn add_terminal(fixture: &Fixture, cx: &mut VisualTestContext, total: usize) {
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.new_terminal_tab(window, cx));
    fixture.wait(cx, "another terminal tab", |ws, _| {
        ws.panes.terminals().count() == total
    });
}

/// `(key, public id)` of every tab, in order.
pub(crate) fn tabs(fixture: &Fixture, cx: &mut VisualTestContext) -> Vec<(u64, String)> {
    fixture.workspace.read_with(cx, |ws, cx| {
        ws.tabs
            .read(cx)
            .tabs()
            .iter()
            .map(|tab| (tab.id, crate::command_exec::tab_public(tab.shared_id)))
            .collect()
    })
}

pub(crate) fn active_tab(fixture: &Fixture, cx: &mut VisualTestContext) -> u64 {
    fixture
        .workspace
        .read_with(cx, |ws, cx| ws.tabs.read(cx).active_id())
}

pub(crate) fn on_tab(id: &str) -> CommandTarget {
    CommandTarget {
        tab: Some(id.to_owned()),
        ..CommandTarget::default()
    }
}
