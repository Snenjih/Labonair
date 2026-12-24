// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::TestAppContext;
use labonair_commands_core::{
    Actor, CommandError, CommandErrorCode, CommandId, CommandResult, CommandTarget,
};
use labonair_terminal::SessionStatus;
use serde_json::Value;

use crate::close_commands::CloseTarget;
use crate::command_test_support::{install, on_pane, open_ssh, open_terminal, run, start};
use crate::test_fixture::Fixture;

fn command_error(result: CommandResult) -> CommandError {
    match result {
        Ok(_) => panic!("expected command to fail"),
        Err(error) => error,
    }
}

fn blocked_ssh_command(cx: &mut TestAppContext, command: CommandId) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &["blocked"], &["blocked"]);
    open_ssh(&fixture, cx, "blocked");
    let error = command_error(run(
        cx,
        command,
        Value::Null,
        Actor::Automation,
        CommandTarget::default(),
    ));
    assert_eq!(error.code, CommandErrorCode::Denied);
}

#[gpui::test]
fn terminal_paste_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::PASTE);
}

#[gpui::test]
fn terminal_paste_text_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::PASTE_TEXT);
}

#[gpui::test]
fn terminal_clear_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::CLEAR);
}

#[gpui::test]
fn terminal_reset_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::RESET);
}

#[gpui::test]
fn terminal_restart_shell_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::RESTART_SHELL);
}

#[gpui::test]
fn terminal_reconnect_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::RECONNECT_TO_HOST);
}

#[gpui::test]
fn terminal_take_resize_control_on_a_blocked_ssh_pane_is_denied(cx: &mut TestAppContext) {
    blocked_ssh_command(cx, labonair_terminal::command_ids::TAKE_RESIZE_CONTROL);
}

#[gpui::test]
fn terminal_clear_on_a_local_pane_succeeds(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    open_terminal(&fixture, cx);
    let result = run(
        cx,
        labonair_terminal::command_ids::CLEAR,
        Value::Null,
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap();
    assert_eq!(result, Value::Null);
}

#[gpui::test]
fn terminal_clear_on_an_editor_pane_is_unavailable(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    fixture.workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_editor_tab(window, cx)
    });
    let error = command_error(run(
        cx,
        labonair_terminal::command_ids::CLEAR,
        Value::Null,
        Actor::Automation,
        CommandTarget::default(),
    ));
    assert_eq!(error.code, CommandErrorCode::Unavailable);
}

#[gpui::test]
fn kill_background_session_for_an_unknown_session_is_no_target(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    let error = command_error(run(
        cx,
        labonair_terminal::command_ids::KILL_BACKGROUND_SESSION,
        serde_json::json!({"session": 999}),
        Actor::User,
        CommandTarget::default(),
    ));
    assert_eq!(error.code, CommandErrorCode::NoTarget);
}

#[gpui::test]
fn terminal_kill_session_with_a_running_job_requires_confirmation_for_automation(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    open_terminal(&fixture, cx);
    let (pane, tab, handle) = fixture.workspace.update(cx, |workspace, cx| {
        let (tab, pane) = workspace.active_pane(cx).expect("active terminal");
        let handle = workspace
            .panes
            .terminal(pane)
            .expect("terminal pane")
            .view
            .read(cx)
            .handle()
            .clone();
        (workspace.public_pane_id(pane), tab, handle)
    });
    handle.write(b"sleep 30\n").expect("start foreground job");
    fixture.wait(cx, "the foreground job", |_, _| handle.has_foreground_job());

    let error = command_error(run(
        cx,
        labonair_terminal::command_ids::KILL_SESSION,
        Value::Null,
        Actor::Automation,
        on_pane(&pane),
    ));
    assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
    assert_eq!(
        fixture
            .workspace
            .read_with(cx, |workspace, _| workspace.closing.prompt()),
        None
    );

    let answer = start(
        cx,
        labonair_terminal::command_ids::KILL_SESSION,
        Value::Null,
        Actor::User,
        on_pane(&pane),
    );
    cx.run_until_parked();
    assert!(
        answer.borrow().is_none(),
        "the user command waits for a decision"
    );
    assert_eq!(
        fixture
            .workspace
            .read_with(cx, |workspace, _| workspace.closing.prompt()),
        Some(CloseTarget::Tab(tab))
    );
    fixture.workspace.update_in(cx, |workspace, window, cx| {
        workspace.confirm_close(CloseTarget::Tab(tab), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(answer.borrow_mut().take().unwrap().unwrap(), Value::Null);
}

#[gpui::test]
fn kill_session_is_unavailable_while_a_space_close_is_waiting(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    open_terminal(&fixture, cx);
    let (pane, handle) = fixture.workspace.update(cx, |workspace, cx| {
        let (_, pane) = workspace.active_pane(cx).expect("active terminal");
        let handle = workspace
            .panes
            .terminal(pane)
            .expect("terminal pane")
            .view
            .read(cx)
            .handle()
            .clone();
        (workspace.public_pane_id(pane), handle)
    });
    fixture.workspace.update(cx, |workspace, cx| {
        let (reply, _receiver) = labonair_commands::decision_channel();
        workspace.spaces_ui.pending_removal =
            Some(crate::close_commands::PendingSpaceRemoval::new(
                workspace.spaces.read(cx).active_id(),
                reply,
            ));
    });

    let error = command_error(run(
        cx,
        labonair_terminal::command_ids::KILL_SESSION,
        Value::Null,
        Actor::User,
        on_pane(&pane),
    ));
    assert_eq!(error.code, CommandErrorCode::Unavailable);
    assert_eq!(handle.status(), SessionStatus::Running);
}
