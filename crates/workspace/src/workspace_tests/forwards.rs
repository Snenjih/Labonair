// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Forward and connection commands against blocked and free hosts.

use super::*;

#[gpui::test]
fn forwards_open_editor_dispatches_a_saved_forward(cx: &mut TestAppContext) {
    use labonair_ssh::ForwardKind;

    let saved = labonair_forwards::SavedForward {
        id: "forward-1".into(),
        kind: ForwardKind::Local,
        name: Some("Database".into()),
        listen_host: "127.0.0.1".into(),
        listen_port: 8080,
        target_host: "database.internal".into(),
        target_port: 5432,
        auto_start: false,
    };
    let saved_for_view = saved.clone();
    let mut host_view = labonair_hosts_host::HostView::disconnected();
    host_view.host_ids = std::rc::Rc::new(|_| vec!["host-1".into()]);
    host_view.saved_forwards = std::rc::Rc::new(move |host_id, _| {
        if host_id == "host-1" {
            vec![saved_for_view.clone()]
        } else {
            Vec::new()
        }
    });
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host-1"], &[]);
    let editor = std::rc::Rc::new(std::cell::RefCell::new(None));
    let editor_event = editor.clone();
    cx.update(|_, cx| {
        cx.subscribe(&fixture.workspace, move |_, event: &WorkspaceEvent, _| {
            if matches!(event, WorkspaceEvent::OpenForwardEditor { .. }) {
                *editor_event.borrow_mut() = Some(event.clone());
            }
        })
        .detach();
    });

    let result = run(
        cx,
        labonair_forwards::palette::OPEN_EDITOR_COMMAND,
        serde_json::json!({"host": "host-1", "forward": "forward-1"}),
        Actor::User,
        CommandTarget::default(),
    );

    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        *editor.borrow(),
        Some(WorkspaceEvent::OpenForwardEditor {
            host_id: Some("host-1".into()),
            quick: None,
            edit: Some(saved),
        })
    );
}

#[gpui::test]
fn forwards_open_editor_on_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &["blocked"]);

    let error = run(
        cx,
        labonair_forwards::palette::OPEN_EDITOR_COMMAND,
        serde_json::json!({"host": "blocked"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Denied);
}

#[gpui::test]
fn a_user_started_forward_asking_for_input_opens_its_prompt(cx: &mut TestAppContext) {
    use labonair_ssh::*;
    let saved = labonair_forwards::SavedForward {
        id: "mine".into(),
        kind: ForwardKind::Local,
        name: None,
        listen_host: "127.0.0.1".into(),
        listen_port: 1,
        target_host: "t".into(),
        target_port: 2,
        auto_start: false,
    };
    let mut host_view = labonair_hosts_host::HostView::disconnected();
    host_view.host_ids = std::rc::Rc::new(|_| vec!["host".into()]);
    host_view.saved_forwards = std::rc::Rc::new(move |host_id, _| {
        if host_id == "host" {
            vec![saved.clone()]
        } else {
            Vec::new()
        }
    });
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);
    let prompts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = prompts.clone();
    cx.update(|_, cx| {
        cx.subscribe(&fixture.workspace, move |_, event: &WorkspaceEvent, _| {
            if let WorkspaceEvent::OpenForwardPrompt(id) = event {
                seen.borrow_mut().push(id.clone());
            }
        })
        .detach();
    });
    let forward = |id: &str, state| ForwardInfo {
        spec: ForwardSpec {
            id: ForwardId(id.into()),
            host_id: "host".into(),
            kind: ForwardKind::Local,
            name: None,
            listen_host: "127.0.0.1".into(),
            listen_port: 1,
            target_host: "t".into(),
            target_port: 2,
        },
        state,
        lifetime: ForwardLifetime::Pinned,
        origin: ForwardOrigin::App,
        bound_port: None,
        connections: 0,
        bytes_in: 0,
        bytes_out: 0,
        saved: false,
    };
    let asking = ForwardState::AwaitingInput(PendingPrompt {
        request_id: PromptRequestId::new("r"),
        hop: None,
        kind: PromptKind::Password,
    });
    let result = run(
        cx,
        labonair_forwards::command_ids::START,
        serde_json::json!({"host": "host", "forward": "mine"}),
        Actor::User,
        CommandTarget::default(),
    );
    assert_eq!(result.unwrap(), serde_json::json!({"forward": "mine"}));
    let list = vec![
        forward("mine", asking.clone()),
        forward("other", asking.clone()),
    ];
    fixture.services.set_forwards(list.clone());
    fixture.wait(cx, "the prompt", |_, _| !prompts.borrow().is_empty());
    fixture.services.set_forwards(list);
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*prompts.borrow(), [ForwardId("mine".into())]);
}

#[gpui::test]
fn forwards_start_on_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &["blocked"]);

    let error = run(
        cx,
        labonair_forwards::command_ids::START,
        serde_json::json!({"host": "blocked", "forward": "forward"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Denied);
}

#[gpui::test]
fn forwards_new_on_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &["blocked"]);

    let error = run(
        cx,
        labonair_forwards::command_ids::NEW,
        serde_json::json!({"host": "blocked", "quick": "-L 8080:localhost:80"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Denied);
}

#[gpui::test]
fn forwards_new_with_a_quick_spec_opens_the_editor_for_a_user(cx: &mut TestAppContext) {
    let mut host_view = labonair_hosts_host::HostView::disconnected();
    host_view.host_ids = std::rc::Rc::new(|_| vec!["host".into()]);
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = opened.clone();
    cx.update(|_, cx| {
        cx.subscribe(&fixture.workspace, move |_, event: &WorkspaceEvent, _| {
            if matches!(event, WorkspaceEvent::OpenForwardEditor { .. }) {
                *seen.borrow_mut() = Some(event.clone());
            }
        })
        .detach();
    });
    let quick = labonair_forwards::parse_quick("-L 8080:localhost:80").unwrap();

    let result = run(
        cx,
        labonair_forwards::command_ids::NEW,
        serde_json::json!({"host": "host", "quick": "-L 8080:localhost:80"}),
        Actor::User,
        CommandTarget::default(),
    );

    assert_eq!(result.unwrap(), serde_json::Value::Null);
    assert_eq!(
        *opened.borrow(),
        Some(WorkspaceEvent::OpenForwardEditor {
            host_id: Some("host".into()),
            quick: Some(quick),
            edit: None,
        })
    );
}

#[gpui::test]
fn forwards_new_public_bind_requires_confirmation_for_automation(cx: &mut TestAppContext) {
    let mut host_view = labonair_hosts_host::HostView::disconnected();
    host_view.host_ids = std::rc::Rc::new(|_| vec!["host".into()]);
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);

    let args = serde_json::json!({"host": "host", "quick": "-L 0.0.0.0:8080:localhost:80"});
    let error = run(
        cx,
        labonair_forwards::command_ids::NEW,
        args.clone(),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
    let mut forced_args = args;
    forced_args["force"] = serde_json::Value::Bool(true);
    let result = run(
        cx,
        labonair_forwards::command_ids::NEW,
        forced_args,
        Actor::Automation,
        CommandTarget::default(),
    );
    assert!(result.unwrap()["forward"].is_string());
}

#[gpui::test]
fn connections_open_ssh_via_with_a_blocked_hop_is_denied_for_automation(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &["target"], &["hop"]);

    let error = run(
        cx,
        labonair_forwards::command_ids::OPEN_SSH_VIA,
        serde_json::json!({"host": "target", "route": ["hop"]}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Denied);
}

#[gpui::test]
fn connections_edit_jump_route_on_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &["blocked"]);

    let error = run(
        cx,
        labonair_forwards::command_ids::EDIT_JUMP_ROUTE,
        serde_json::json!({"host": "blocked"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::Denied);
}

fn saved_forward_for_test(id: &str) -> labonair_forwards::SavedForward {
    labonair_forwards::SavedForward {
        id: id.into(),
        kind: labonair_ssh::ForwardKind::Local,
        name: None,
        listen_host: "127.0.0.1".into(),
        listen_port: 8080,
        target_host: "localhost".into(),
        target_port: 80,
        auto_start: false,
    }
}

fn host_view_with_saved_forwards(
    forwards: Vec<labonair_forwards::SavedForward>,
) -> labonair_hosts_host::HostView {
    let mut host_view = labonair_hosts_host::HostView::disconnected();
    host_view.host_ids = std::rc::Rc::new(|_| vec!["host".into()]);
    host_view.saved_forwards = std::rc::Rc::new(move |host_id, _| {
        if host_id == "host" {
            forwards.clone()
        } else {
            Vec::new()
        }
    });
    host_view
}

#[gpui::test]
fn forwards_start_on_a_free_host_returns_the_forward_id(cx: &mut TestAppContext) {
    let host_view = host_view_with_saved_forwards(vec![saved_forward_for_test("forward-1")]);
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);

    let result = run(
        cx,
        labonair_forwards::command_ids::START,
        serde_json::json!({"host": "host", "forward": "forward-1"}),
        Actor::User,
        CommandTarget::default(),
    );

    assert_eq!(result.unwrap(), serde_json::json!({"forward": "forward-1"}));
}

#[gpui::test]
fn forwards_stop_of_an_unknown_forward_is_no_target(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);

    let error = run(
        cx,
        labonair_forwards::command_ids::STOP,
        serde_json::json!({"forward": "missing"}),
        Actor::User,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::NoTarget);
}

#[gpui::test]
fn forwards_delete_requires_confirmation_for_automation(cx: &mut TestAppContext) {
    let host_view = host_view_with_saved_forwards(vec![saved_forward_for_test("forward")]);
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);

    let error = run(
        cx,
        labonair_forwards::command_ids::DELETE,
        serde_json::json!({"host": "host", "forward": "forward"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
}

#[gpui::test]
fn forwards_delete_of_an_unknown_forward_is_no_target_before_confirmation(cx: &mut TestAppContext) {
    let host_view = host_view_with_saved_forwards(Vec::new());
    let (fixture, cx) = Fixture::new_with_host_view(cx, host_view);
    install(&fixture, cx, &["host"], &[]);

    let error = run(
        cx,
        labonair_forwards::command_ids::DELETE,
        serde_json::json!({"host": "host", "forward": "missing"}),
        Actor::Automation,
        CommandTarget::default(),
    )
    .unwrap_err();

    assert_eq!(error.code, CommandErrorCode::NoTarget);
}

#[gpui::test]
fn forwards_stop_all_is_a_registered_command(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);

    let result = run(
        cx,
        labonair_forwards::command_ids::STOP_ALL,
        serde_json::Value::Null,
        Actor::User,
        CommandTarget::default(),
    );

    assert_eq!(result.unwrap(), serde_json::Value::Null);
}
