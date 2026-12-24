// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Characterization tests of the assembled [`crate::Workspace`].

#![allow(
    clippy::unwrap_used,
    reason = "test code: a panic is the failure signal"
)]

use std::time::{Duration, Instant};

use gpui::{BorrowAppContext, TestAppContext};
use labonair_commands::{CommandDescriptor, Commands};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandErrorCode, CommandId, CommandTarget, ResultSchema,
    Scope,
};
use labonair_panel::DockPosition;
use labonair_ssh::SshRemoteSave;
use labonair_terminal::{BackgroundSession, HostedLink, HostedSshSession, SessionStatus};

use crate::command_test_support::{install, run, start};
use crate::pane::SplitDirection;
use crate::pane_kind::PaneKind;
use crate::session_v3::{HostKind, PaneSessionKind, PaneSessionSnapshot};
use crate::test_fixture::Fixture;
use crate::{QuitKind, Workspace, WorkspaceEvent};

fn open_terminal(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> u64 {
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.new_terminal_tab(window, cx));
    fixture.wait(cx, "the terminal tab", |ws, _| {
        ws.panes.terminals().count() == 1
    });
    fixture
        .workspace
        .read_with(cx, |ws, cx| ws.tabs.read(cx).active_id())
}

#[gpui::test]
fn completed_agent_badge_clears_when_its_tab_is_activated(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let completed_tab = open_terminal(&fixture, cx);
    let completed_pane = fixture
        .workspace
        .read_with(cx, |workspace, _| workspace.focused_pane(completed_tab));
    fixture.workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_terminal_tab(window, cx)
    });
    fixture.wait(cx, "the second terminal tab", |workspace, cx| {
        workspace.tabs.read(cx).tabs().len() == 2
            && workspace.tabs.read(cx).active_id() != completed_tab
    });
    fixture.workspace.update(cx, |workspace, _| {
        workspace
            .panes
            .record_mut(completed_pane)
            .agent_done_pending = true;
    });
    fixture.workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.tab_agent_badge(completed_tab, cx),
            Some(labonair_terminal::agent::AgentStatus::Done)
        );
    });

    fixture.workspace.update(cx, |workspace, cx| {
        workspace.acknowledge_agent_badges(completed_tab, cx);
    });
    fixture.workspace.read_with(cx, |workspace, _| {
        assert!(workspace
            .panes
            .record(completed_pane)
            .is_some_and(|record| record.agent_done_pending));
    });

    fixture.workspace.update(cx, |workspace, cx| {
        workspace
            .tabs
            .update(cx, |tabs, cx| tabs.set_active(completed_tab, cx));
    });
    fixture.wait(
        cx,
        "the completion badge acknowledgement",
        |workspace, _| {
            workspace
                .panes
                .record(completed_pane)
                .is_some_and(|record| !record.agent_done_pending)
        },
    );
    fixture.workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.tab_agent_badge(completed_tab, cx), None);
    });
}

#[gpui::test]
fn selecting_for_compare_without_an_editor_clears_the_previous_selection(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    let error = fixture.workspace.update(cx, |workspace, cx| {
        workspace.project_diff.compare_mark = Some("previous.rs".to_string());
        workspace
            .select_for_diff_compare(cx)
            .expect_err("no editor file is active")
    });
    assert_eq!(error.code, CommandErrorCode::NoTarget);
    fixture.workspace.read_with(cx, |workspace, _| {
        assert!(workspace.project_diff.compare_mark.is_none())
    });
}

fn assert_no_pane_state(ws: &Workspace, cx: &gpui::App) {
    assert!(ws.remote_edits.read(cx).is_empty(), "remote_edits");
    assert_eq!(ws.panes.records().count(), 0, "pane records");
    assert!(ws.layouts.is_empty(), "layouts");
    assert!(ws.shared.panes.is_empty(), "pane_sync");
    assert!(ws.pane_ui.motion.is_empty(), "pane_motion");
    assert!(ws.editors.is_empty(), "editors");
}

#[gpui::test]
fn closing_panes_and_tabs_releases_all_pane_state(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let tab = open_terminal(&fixture, cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.split_focused(SplitDirection::Right, window, cx)
    });
    fixture.wait(cx, "the split pane", |ws, _| {
        ws.panes.terminals().count() == 2
    });
    let closed = fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.sync_agents(cx);
        let pane = ws.focused_pane(tab);
        ws.panes.record_mut(pane).label = Some("label".into());
        ws.do_close_pane(pane, window, cx);
        pane
    });
    fixture.wait(cx, "the pane to close", |ws, _| {
        ws.panes.terminals().count() == 1
    });
    fixture.workspace.read_with(cx, |ws, _| {
        assert!(ws.panes.record(closed).is_none());
    });

    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.do_close(tab, window, cx));
    fixture.wait(cx, "the tab to close", |ws, cx| ws.tabs.read(cx).is_empty());
    fixture.workspace.read_with(cx, assert_no_pane_state);
}

#[gpui::test]
fn stacked_tab_icons_follow_focus_recency(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let tab = open_terminal(&fixture, cx);
    let first = fixture
        .workspace
        .read_with(cx, |ws, _| ws.focused_pane(tab));

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.split_focused(SplitDirection::Right, window, cx)
    });
    fixture.wait(cx, "the split pane", |ws, _| {
        ws.tab_pane_ids(tab).len() == 2
    });
    let second = fixture
        .workspace
        .read_with(cx, |ws, _| ws.focused_pane(tab));
    fixture.workspace.read_with(cx, |ws, _| {
        assert_eq!(
            ws.tab_pane_icon_order(tab, &ws.tab_pane_ids(tab)),
            [second, first]
        );
    });

    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.activate_pane(first, window, cx));
    fixture.workspace.read_with(cx, |ws, _| {
        assert_eq!(
            ws.tab_pane_icon_order(tab, &ws.tab_pane_ids(tab)),
            [first, second]
        );
    });
}

#[gpui::test]
fn dock_layout_saves_the_last_change_and_flushes_on_quit(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let path = fixture.dirs.config.join(crate::layout::LAYOUT_FILE);
    let saved = || crate::layout::load_from(&path).map(|s| s.primary_position());
    let change = |cx: &mut gpui::VisualTestContext, position| {
        fixture.workspace.update(cx, |ws, cx| {
            ws.docks.set_primary(position);
            ws.docks.persist(cx);
        });
    };

    change(cx, DockPosition::Right);
    change(cx, DockPosition::Bottom);
    assert_eq!(saved(), None);
    cx.executor().advance_clock(Duration::from_millis(301));
    cx.run_until_parked();
    assert_eq!(saved(), Some(DockPosition::Bottom));

    change(cx, DockPosition::Right);
    cx.cx.update(|cx| cx.shutdown());
    assert_eq!(saved(), Some(DockPosition::Right));
}

/// A server session no pane of the window holds.
fn orphan_session(fixture: &Fixture, cx: &mut gpui::VisualTestContext) -> u64 {
    let (session, handle) = fixture.workspace.update(cx, |ws, cx| {
        let (session, handle, _) = ws.spawn_session(None, None, cx).unwrap();
        (session, handle)
    });
    fixture.wait(cx, "the server session", |_, _| {
        handle.host_session_id() != 0
    });
    fixture
        .workspace
        .update(cx, |ws, _| ws.registry.close(session));
    handle.host_session_id()
}

#[gpui::test]
fn open_background_session_opens_a_tab(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    let session = orphan_session(&fixture, cx);

    run(
        cx,
        labonair_terminal::command_ids::OPEN_BACKGROUND_SESSION,
        serde_json::json!({"session": session}),
        Actor::User,
        CommandTarget::default(),
    )
    .expect("background session opened");

    fixture.workspace.read_with(cx, |ws, cx| {
        assert_eq!(ws.panes.terminals().count(), 1);
        assert_eq!(ws.tabs.read(cx).tabs().len(), 1);
    });
}

#[gpui::test]
fn kill_background_session_waits_for_confirmation_and_host_result(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &[], &[]);
    let session = orphan_session(&fixture, cx);
    let answer = start(
        cx,
        labonair_terminal::command_ids::KILL_BACKGROUND_SESSION,
        serde_json::json!({"session": session}),
        Actor::User,
        CommandTarget::default(),
    );

    fixture.wait(cx, "the host confirmation", |ws, _| {
        ws.pending_host_confirmation.is_some()
    });
    assert!(answer.borrow().is_none());

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.confirm_host_confirmation(window, cx)
    });
    fixture.wait(cx, "the host session to end", |_, _| {
        !fixture.sessions().contains(&session)
    });
    fixture.wait(cx, "the command result", |_, _| answer.borrow().is_some());
    assert!(
        matches!(answer.borrow().as_ref(), Some(Ok(_))),
        "kill result: {:?}",
        answer.borrow()
    );
}

#[gpui::test]
fn a_failed_space_lookup_keeps_hosted_sessions(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let orphan = orphan_session(&fixture, cx);
    fixture.break_space_lookup(cx);
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.sweep_unheld_sessions(window, cx));
    for _ in 0..25 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    let states = fixture.session_states();
    assert!(
        states.iter().any(|(id, _)| *id == orphan),
        "orphan {orphan} vanished; hosted (id, status): {states:?}"
    );
}

#[gpui::test]
fn a_successful_space_lookup_ends_unheld_sessions(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let orphan = orphan_session(&fixture, cx);
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.sweep_unheld_sessions(window, cx));
    let start = Instant::now();
    while fixture.sessions().contains(&orphan) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "session not ended"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn saving_again_retries_a_failed_upload(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let temp = fixture.root.join("remote.txt");
    std::fs::write(&temp, "server\n").unwrap();
    fixture
        .remote_files
        .saves
        .lock()
        .unwrap()
        .extend([Err("connection lost".to_string()), Ok(SshRemoteSave::Saved)]);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_remote_edit(
            "session".into(),
            "/srv/remote.txt".into(),
            "host".into(),
            temp.to_string_lossy().into_owned(),
            window,
            cx,
        )
    });
    fixture.wait(cx, "the file to load", |ws, cx| {
        ws.editors.values().any(|e| e.read(cx).path().is_some())
    });
    let (slot, editor) = fixture.workspace.read_with(cx, |ws, _| {
        let (slot, editor) = ws.editors.iter().next().unwrap();
        (*slot, editor.clone())
    });
    editor.update(cx, |editor, cx| {
        editor.dispatch_registered_command(labonair_editor::command_ids::DUPLICATE_LINES, cx);
    });
    fixture.wait(cx, "the edit", |_, cx| editor.read(cx).is_dirty());
    editor.update(cx, |editor, cx| editor.save(cx));
    fixture.wait(cx, "the failed upload", |_, cx| {
        !editor.read(cx).is_dirty() && fixture.remote_files.saves.lock().unwrap().len() == 1
    });
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();

    editor.update(cx, |editor, cx| editor.save(cx));
    fixture.wait(cx, "the retry", |ws, cx| !ws.editor_unsaved(slot, cx));
    assert!(fixture.remote_files.saves.lock().unwrap().is_empty());
}

#[gpui::test]
fn a_stalled_host_does_not_block_restoring_or_restarting(cx: &mut TestAppContext) {
    let (mut fixture, cx) = Fixture::new(cx);
    let tab = open_terminal(&fixture, cx);
    fixture.stop_server();
    fixture.wait(cx, "the pane to notice", |ws, cx| {
        ws.panes
            .terminals()
            .map(|(_, e)| e)
            .all(|entry| entry.view.read(cx).handle().hosted_link() == HostedLink::HostStopped)
    });
    let _stalled = fixture.stall_server();
    let background = BackgroundSession {
        id: 3,
        pane_tag: Some("background-tag".into()),
        persist_key: String::new(),
        label: None,
        cwd: None,
        title: None,
        exited: false,
        attached: false,
        attached_count: 0,
        foreground: None,
        restored: false,
    };

    let started = Instant::now();
    fixture.workspace.update_in(cx, |ws, window, cx| {
        let pane = ws.focused_pane(tab);
        let stored = PaneSessionSnapshot {
            kind: PaneSessionKind::Ssh,
            cwd: None,
            host_id: Some("host".into()),
            scrollback_id: Some("tag".into()),
            resume_command: None,
            host_session_id: Some(1),
            host_kind: HostKind::Detached,
        };
        ws.shared.restore_alive_ssh = vec![HostedSshSession {
            wire_id: 1,
            ssh_id: "tag".into(),
            host_id: "host".into(),
            connected: true,
            pane_tag: Some("tag".into()),
        }];
        assert!(ws.restore_hosted_ssh_pane(tab, pane, "host", &stored, window, cx));
        ws.open_adopted_tab(&background, window, cx, None);
        let local = PaneSessionSnapshot {
            kind: PaneSessionKind::Local,
            cwd: None,
            host_id: None,
            scrollback_id: Some("local-tag".into()),
            resume_command: None,
            host_session_id: Some(2),
            host_kind: HostKind::Detached,
        };
        ws.shared.restore_alive = Some(vec![BackgroundSession {
            id: 2,
            pane_tag: Some("local-tag".into()),
            ..background.clone()
        }]);
        let mut gate = crate::resume::AutoRunGate::default();
        assert!(ws.restore_hosted_pane(tab, pane, &local, &mut gate, window, cx));
        ws.start_host_new_shell(Some(pane), window, cx);
    });
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the UI thread waited for the host: {:?}",
        started.elapsed()
    );
}

#[gpui::test]
fn a_remote_edit_stays_unsaved_until_the_server_accepts_it(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let temp = fixture.root.join("remote.txt");
    std::fs::write(&temp, "server\n").unwrap();
    fixture.remote_files.saves.lock().unwrap().extend([
        Ok(SshRemoteSave::ChangedOnServer),
        Err("connection lost".to_string()),
        Ok(SshRemoteSave::Saved),
    ]);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_remote_edit(
            "session".into(),
            "/srv/remote.txt".into(),
            "host".into(),
            temp.to_string_lossy().into_owned(),
            window,
            cx,
        )
    });
    fixture.wait(cx, "the file to load", |ws, cx| {
        ws.editors.values().any(|e| e.read(cx).path().is_some())
    });
    let (slot, editor) = fixture.workspace.read_with(cx, |ws, _| {
        let (slot, editor) = ws.editors.iter().next().unwrap();
        (*slot, editor.clone())
    });

    for (attempt, accepted) in [false, false, true].into_iter().enumerate() {
        editor.update(cx, |editor, cx| {
            editor.dispatch_registered_command(labonair_editor::command_ids::DUPLICATE_LINES, cx);
        });
        fixture.wait(cx, "the edit", |_, cx| editor.read(cx).is_dirty());
        editor.update(cx, |editor, cx| editor.save(cx));
        fixture.wait(cx, "the upload", |_, cx| {
            !editor.read(cx).is_dirty()
                && fixture.remote_files.saves.lock().unwrap().len() == 2 - attempt
        });
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        fixture.workspace.read_with(cx, |ws, cx| {
            assert_eq!(ws.close_requires_confirmation(slot, cx), !accepted);
            assert_eq!(ws.tabs.read(cx).get(slot).unwrap().dirty, !accepted);
        });
        if attempt == 0 {
            fixture.workspace.update_in(cx, |ws, window, cx| {
                ws.request_close(slot, window, cx);
                assert_eq!(
                    ws.closing.prompt(),
                    Some(crate::close_commands::CloseTarget::Tab(slot))
                );
                ws.cancel_pending_close(window, cx);
            });
        }
    }
}

#[gpui::test]
fn a_stalled_host_does_not_block_new_terminals_or_ssh_panes(cx: &mut TestAppContext) {
    let (mut fixture, cx) = Fixture::new(cx);
    let _stalled = fixture.stall_server();
    std::thread::sleep(Duration::from_millis(200));

    let started = Instant::now();
    let terminal = fixture.workspace.update(cx, |ws, cx| {
        let (_, handle, _) = ws.spawn_session(None, None, cx).unwrap();
        handle.write(b"typed early").unwrap();
        assert!(ws.new_ssh_session("host", cx).is_some());
        handle
    });
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the UI thread waited for the host: {:?}",
        started.elapsed()
    );
    fixture.wait(cx, "the failed start", |_, _| {
        terminal.drain_events();
        matches!(terminal.status(), SessionStatus::Exited(_))
    });
}

#[gpui::test]
fn a_view_closed_before_its_session_exists_leaves_none_behind(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let before = fixture.sessions();
    fixture.workspace.update(cx, |ws, cx| {
        let (session, _, _) = ws.spawn_session(None, None, cx).unwrap();
        ws.registry.close(session);
    });
    for _ in 0..50 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fixture.sessions(), before);
}

#[gpui::test]
fn quitting_asks_before_discarding_unsent_remote_edits(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let temp = fixture.root.join("remote.txt");
    std::fs::write(&temp, "server\n").unwrap();
    fixture
        .remote_files
        .saves
        .lock()
        .unwrap()
        .push_back(Err("connection lost".to_string()));
    let ask = |cx: &mut gpui::VisualTestContext, kind| {
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.request_quit(kind, false, false, window, cx)
        })
    };
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_remote_edit(
            "session".into(),
            "/srv/remote.txt".into(),
            "host".into(),
            temp.to_string_lossy().into_owned(),
            window,
            cx,
        )
    });
    fixture.wait(cx, "the file to load", |ws, cx| {
        ws.editors.values().any(|e| e.read(cx).path().is_some())
    });
    assert!(!ask(cx, QuitKind::App));

    let editor = fixture
        .workspace
        .read_with(cx, |ws, _| ws.editors.values().next().unwrap().clone());
    editor.update(cx, |editor, cx| {
        editor.dispatch_registered_command(labonair_editor::command_ids::DUPLICATE_LINES, cx);
    });
    fixture.wait(cx, "the edit", |_, cx| editor.read(cx).is_dirty());
    assert!(ask(cx, QuitKind::Window), "an unsaved remote buffer");

    editor.update(cx, |editor, cx| editor.save(cx));
    fixture.wait(cx, "the failed upload", |_, cx| {
        !editor.read(cx).is_dirty() && fixture.remote_files.saves.lock().unwrap().is_empty()
    });
    for kind in [
        QuitKind::Window,
        QuitKind::App,
        QuitKind::StopAll,
        QuitKind::Restart,
    ] {
        assert!(ask(cx, kind), "a rejected upload, {kind:?}");
    }
    fixture.workspace.update(cx, |ws, cx| {
        assert!(ws.quit_prompt(cx).message.contains("/srv/remote.txt"));
    });
}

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

#[gpui::test]
fn retiring_an_ssh_tab_that_is_not_closed_keeps_its_connection(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab("host".into(), window, cx)
    });
    let tab = fixture
        .workspace
        .read_with(cx, |ws, _| ws.panes.ssh_links().next().unwrap().tab_id);
    fixture.wait(cx, "the connect", |_, _| {
        fixture.services.connects.lock().unwrap().len() == 1
    });
    fixture.workspace.update(cx, |ws, cx| {
        let tab = ws.tabs.read(cx).get(tab).cloned().unwrap();
        ws.retire_tab(&tab, cx);
    });
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(100));
    assert!(fixture.services.disconnects.lock().unwrap().is_empty());
    fixture
        .workspace
        .read_with(cx, |ws, _| assert!(ws.panes.ssh_links().next().is_none()));
}

#[gpui::test]
fn ssh_prompts_answer_cancel_and_leave_with_their_pane(cx: &mut TestAppContext) {
    use crate::ssh_connection::ConnectionState;
    use labonair_ssh::SshConnectionEvent as Event;
    let (fixture, cx) = Fixture::new(cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab("host".into(), window, cx)
    });
    let (ssh_id, tab) = fixture.workspace.read_with(cx, |ws, _| {
        let link = ws.panes.ssh_links().next().unwrap();
        (link.ssh_id.clone(), link.tab_id)
    });
    fixture.wait(cx, "the first connect", |_, _| {
        fixture.services.connects.lock().unwrap().len() == 1
    });

    let key = |cx: &mut gpui::VisualTestContext, name: &str| {
        let event = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke {
                key: name.into(),
                key_char: (name.len() == 1).then(|| name.to_string()),
                ..Default::default()
            },
            is_held: false,
        };
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.ssh_ui
                .connect
                .update(cx, |c, cx| c.on_prompt_key(&event, window, cx))
        });
    };
    let state = |cx: &mut gpui::VisualTestContext| {
        fixture.workspace.read_with(cx, |ws, cx| {
            let store = ws.ssh_store(cx);
            let store = store.read(cx);
            store.get(&ssh_id).map(|e| (e.state, e.error.clone()))
        })
    };
    let passphrase = || Event::PassphraseRequired {
        session_id: ssh_id.clone(),
    };

    fixture
        .workspace
        .update(cx, |ws, cx| ws.handle_ssh_event(passphrase(), cx));
    for name in ["p", "x", "backspace", "w", "enter"] {
        key(cx, name);
    }
    fixture.wait(cx, "the retry", |_, _| {
        fixture.services.connects.lock().unwrap().len() == 2
    });
    assert_eq!(
        fixture.services.connects.lock().unwrap()[1],
        (Some("pw".to_string()), None)
    );

    fixture
        .workspace
        .update(cx, |ws, cx| ws.handle_ssh_event(passphrase(), cx));
    key(cx, "escape");
    assert_eq!(
        state(cx),
        Some((
            ConnectionState::Error,
            Some("Authentication cancelled.".to_string())
        ))
    );

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.handle_ssh_event(passphrase(), cx);
        ws.do_close(tab, window, cx);
    });
    fixture.wait(cx, "the tab to close", |ws, cx| ws.tabs.read(cx).is_empty());
    assert_eq!(state(cx), None);
    fixture.workspace.read_with(cx, |ws, cx| {
        assert!(!ws.ssh_ui.connect.read(cx).has_prompt());
        assert_no_pane_state(ws, cx);
    });
}

#[gpui::test]
fn active_remote_target_uses_the_ssh_transport_identity(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab("host".into(), window, cx)
    });
    fixture.wait(cx, "the SSH pane", |ws, _| {
        ws.panes.ssh_links().count() == 1
    });

    let (remote, ssh_id) = fixture.workspace.read_with(cx, |ws, cx| {
        let ssh_id = ws.panes.ssh_links().next().unwrap().ssh_id.clone();
        (ws.active_remote_target(cx), ssh_id)
    });
    assert_eq!(remote, Some(("host".to_string(), ssh_id)));
}

#[gpui::test]
fn project_search_lives_with_the_editor_that_started_it(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    let file = fixture.root.join("notes.txt");
    std::fs::write(&file, "hay\nneedle\n").unwrap();
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_file(file.to_string_lossy().into_owned(), false, window, cx)
    });
    fixture.wait(cx, "the file to load", |ws, cx| {
        ws.editors.values().any(|e| e.read(cx).path().is_some())
    });
    let tab = fixture
        .workspace
        .read_with(cx, |ws, cx| ws.tabs.read(cx).active_id());
    let search = |cx: &mut gpui::VisualTestContext| {
        fixture.workspace.update(cx, |ws, cx| {
            ws.project_search_set(
                labonair_editor::ProjectSearchQuery::new("needle", Default::default(), 200),
                cx,
            )
        });
        fixture.wait(cx, "the hit", |ws, cx| {
            ws.project_search_snapshot(cx)
                .is_some_and(|s| !s.hits.is_empty())
        });
    };
    search(cx);
    fixture.workspace.update(cx, |ws, cx| ws.search_end(cx));
    fixture.workspace.read_with(cx, |ws, cx| {
        assert!(ws.project_search_snapshot(cx).is_none())
    });
    search(cx);
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.do_close(tab, window, cx));
    fixture.wait(cx, "the tab to close", |ws, cx| ws.tabs.read(cx).is_empty());
    fixture.workspace.read_with(cx, |ws, cx| {
        assert!(ws.project_search_snapshot(cx).is_none())
    });
}

#[gpui::test]
fn inline_name_fields_commit_on_enter_and_drop_on_escape(cx: &mut TestAppContext) {
    use labonair_ui_kit::InputEvent;
    let (fixture, cx) = Fixture::new(cx);
    let tab = open_terminal(&fixture, cx);
    let space = fixture
        .workspace
        .read_with(cx, |ws, cx| ws.spaces.read(cx).active_id());
    let type_name = |cx: &mut gpui::VisualTestContext, text: &str| {
        let input = fixture
            .workspace
            .read_with(cx, |ws, _| ws.rename_input.clone());
        input.update_in(cx, |input, window, cx| {
            input.set_value(text.to_string(), window, cx);
            cx.emit(InputEvent::PressEnter { secondary: false });
        });
        cx.run_until_parked();
    };
    let title = |cx: &mut gpui::VisualTestContext| {
        fixture
            .workspace
            .read_with(cx, |ws, cx| ws.tabs.read(cx).get(tab).unwrap().label())
    };

    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.begin_tab_rename(tab, window, cx));
    type_name(cx, "  build  ");
    fixture.wait(cx, "the new title", |ws, cx| {
        ws.tabs.read(cx).get(tab).unwrap().label() == "build"
    });

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.begin_tab_rename(tab, window, cx);
        let escape = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("escape").unwrap(),
            is_held: false,
        };
        ws.on_rename_key(&escape, window, cx);
    });
    type_name(cx, "dropped");
    assert_eq!(title(cx), "build");

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.begin_space_rename(space, window, cx)
    });
    type_name(cx, "ops");
    fixture.workspace.read_with(cx, |ws, cx| {
        assert_eq!(ws.spaces.read(cx).get(space).unwrap().name, "ops");
        assert_eq!(ws.tabs.read(cx).get(tab).unwrap().label(), "build");
    });
}

fn lsp_fixture_binary() -> String {
    let built = std::process::Command::new(env!("CARGO"))
        .args(["build", "-p", "labonair-editor", "--bin"])
        .arg("labonair-editor-lsp-fixture")
        .status()
        .unwrap();
    assert!(built.success());
    let test = std::env::current_exe().unwrap();
    let profile = test.parent().unwrap().parent().unwrap();
    let binary = profile.join("labonair-editor-lsp-fixture");
    binary.to_str().unwrap().to_string()
}

fn open_with_fake_server(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    args: &[&str],
) -> gpui::Entity<labonair_editor_ui::EditorView> {
    let spec = labonair_editor::ServerSpec {
        program: lsp_fixture_binary(),
        args: args.iter().map(ToString::to_string).collect(),
        env: Vec::new(),
        languages: vec![labonair_editor::Language::Rust],
        root_markers: vec!["Cargo.toml"],
        initialization_options: Default::default(),
        requires_trust: false,
    };
    let file = fixture.dirs.data.join("with space.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.editor_services.language_servers = labonair_editor::LanguageServers::new(
            ws.tokio.clone(),
            vec![spec],
            None,
            ws_trust_file(&fixture.dirs),
        );
        ws.open_file(file.to_str().unwrap().to_string(), false, window, cx);
    });
    fixture
        .workspace
        .read_with(cx, |ws, _| ws.editors.values().next().unwrap().clone())
}

#[gpui::test]
fn an_opened_file_is_served_by_a_language_server_until_its_tab_closes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let marker = format!("lsp-lifecycle-{}", std::process::id());
    let editor = open_with_fake_server(&fixture, cx, &[&marker]);
    fixture.wait(cx, "diagnostics from the server", |_, cx| {
        editor
            .read(cx)
            .diagnostics()
            .iter()
            .any(|item| item.message == "fixture diagnostic")
    });
    assert!(server_is_running(&marker));
    drop(editor);
    fixture
        .workspace
        .update_in(cx, |ws, window, cx| ws.close_active(window, cx));
    fixture.wait(cx, "the tab to close", |ws, _| ws.editors.is_empty());
    fixture.wait(cx, "the server to stop", |_, _| !server_is_running(&marker));
}

fn server_is_running(marker: &str) -> bool {
    std::process::Command::new("pgrep")
        .args(["-f", marker])
        .output()
        .unwrap()
        .status
        .success()
}

#[gpui::test]
fn diagnostics_are_pulled_again_when_the_server_asks(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let editor = open_with_fake_server(&fixture, cx, &["pull-diagnostics", "refresh-diagnostics"]);
    fixture.wait(cx, "the refreshed diagnostics", |_, cx| {
        editor
            .read(cx)
            .diagnostics()
            .iter()
            .any(|item| item.message == "pull fixture diagnostic")
    });
}

#[gpui::test]
fn a_crashing_language_server_is_reported_once_and_not_restarted(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let editor = open_with_fake_server(&fixture, cx, &["crash-after-open"]);
    let reports = |cx: &gpui::App| {
        labonair_notifications::notification_center(cx)
            .read(cx)
            .snapshots()
            .iter()
            .filter(|item| item.title.as_ref() == "Language server unavailable")
            .count()
    };
    fixture.wait(cx, "the crash report", |_, cx| reports(cx) == 1);
    editor.read_with(cx, |editor, _| {
        assert_eq!(
            editor.language_service_snapshot().status,
            labonair_editor::LanguageServiceRuntimeStatus::Crashed
        );
    });
}

fn ws_trust_file(dirs: &crate::WorkspaceDirs) -> std::path::PathBuf {
    dirs.data.join("trusted_projects.json")
}

/// A TypeScript project and a Workspace served by a fake server that needs
/// trust, as after an app start.
fn trust_project(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    marker: &str,
) -> std::path::PathBuf {
    cx.update(|_, cx| {
        let user = fixture.dirs.config.join("settings.json");
        cx.set_global(labonair_settings::SettingsStore::new(user));
    });
    let project = fixture.root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("main.ts"), "let a = 1;\n").unwrap();
    let spec = labonair_editor::ServerSpec {
        program: lsp_fixture_binary(),
        args: vec![marker.to_string()],
        env: Vec::new(),
        languages: vec![labonair_editor::Language::TypeScript],
        root_markers: vec!["package.json"],
        initialization_options: Default::default(),
        requires_trust: true,
    };
    let trust = ws_trust_file(&fixture.dirs);
    fixture.workspace.update(cx, |ws, _| {
        ws.editor_services.language_servers =
            labonair_editor::LanguageServers::new(ws.tokio.clone(), vec![spec], None, trust);
    });
    project
}

fn open_and_expect_server(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    file: &std::path::Path,
    marker: &str,
    expected: bool,
) {
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_file(file.to_str().unwrap().to_string(), false, window, cx);
    });
    if expected {
        fixture.wait(cx, "the server to start", |_, _| server_is_running(marker));
    } else {
        for _ in 0..25 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!server_is_running(marker));
    }
}

/// Space changes are debounced by executor timers, which only move when the
/// test advances the clock.
fn wait_with_timers(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    what: &str,
    mut ready: impl FnMut(&crate::Workspace) -> bool,
) {
    for _ in 0..500 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        if fixture.workspace.read_with(cx, |ws, _| ready(ws)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn switch_and_settle(fixture: &Fixture, cx: &mut gpui::VisualTestContext, space: u64) {
    fixture
        .workspace
        .update(cx, |ws, cx| ws.switch_space(space, cx));
    wait_with_timers(fixture, cx, "the Space switch", |ws| {
        !ws.shared.transition_pending && ws.shared.pending_join.is_none()
    });
}

fn open_project_and_wait_for_question(
    fixture: &Fixture,
    cx: &mut gpui::VisualTestContext,
    project: &std::path::Path,
) {
    fixture.workspace.update(cx, |ws, cx| {
        ws.create_space_from_project(project.to_path_buf(), cx);
    });
    wait_with_timers(fixture, cx, "the trust question", |ws| {
        ws.project_trust.prompt.is_some()
            && !ws.shared.transition_pending
            && ws.shared.pending_join.is_none()
    });
}

#[gpui::test]
fn a_server_waits_for_the_answer_and_starts_on_yes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let marker = format!("lsp-trust-yes-{}", std::process::id());
    let project = trust_project(&fixture, cx, &marker);
    open_project_and_wait_for_question(&fixture, cx, &project);
    open_and_expect_server(&fixture, cx, &project.join("main.ts"), &marker, false);

    fixture
        .workspace
        .update(cx, |ws, cx| ws.answer_project_trust(true, cx));
    fixture.wait(cx, "the server to start", |_, _| server_is_running(&marker));

    let servers = labonair_editor::LanguageServers::system(
        fixture.workspace.read_with(cx, |ws, _| ws.tokio.clone()),
        ws_trust_file(&fixture.dirs),
    );
    assert!(servers.undecided_project(&project).is_none());
    assert!(servers.permits(
        &project.join("main.ts"),
        labonair_editor::Language::TypeScript
    ));
}

#[gpui::test]
fn a_declined_project_gets_no_server_and_is_not_asked_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let marker = format!("lsp-trust-no-{}", std::process::id());
    let project = trust_project(&fixture, cx, &marker);
    open_project_and_wait_for_question(&fixture, cx, &project);
    fixture
        .workspace
        .update(cx, |ws, cx| ws.answer_project_trust(false, cx));
    fixture.wait(cx, "the stored answer", |ws, _| {
        ws.editor_services
            .language_servers
            .undecided_project(&project)
            .is_none()
    });
    open_and_expect_server(&fixture, cx, &project.join("main.ts"), &marker, false);
}

#[gpui::test]
fn a_dismissed_question_returns_and_loose_typescript_gets_no_server(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (fixture, cx) = Fixture::new(cx);
    let marker = format!("lsp-trust-loose-{}", std::process::id());
    let project = trust_project(&fixture, cx, &marker);
    let loose = fixture.root.join("loose.ts");
    std::fs::write(&loose, "let a = 1;\n").unwrap();
    open_and_expect_server(&fixture, cx, &loose, &marker, false);

    let before = fixture
        .workspace
        .read_with(cx, |ws, cx| ws.spaces.read(cx).active_id());
    open_project_and_wait_for_question(&fixture, cx, &project);
    let space = fixture
        .workspace
        .read_with(cx, |ws, cx| ws.spaces.read(cx).active_id());
    fixture
        .workspace
        .update(cx, |ws, cx| ws.dismiss_project_trust(cx));
    open_and_expect_server(&fixture, cx, &project.join("main.ts"), &marker, false);

    switch_and_settle(&fixture, cx, before);
    switch_and_settle(&fixture, cx, space);
    wait_with_timers(&fixture, cx, "the question again", |ws| {
        ws.project_trust.prompt.is_some()
    });
}

#[gpui::test]
fn registered_header_entries_join_the_panes_own_and_terminals_fill_with_their_surface(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    let tab = open_terminal(&fixture, cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.register_pane_header(
            PaneKind::Terminal,
            std::rc::Rc::new(|_, _, _, _| {
                let mut header = labonair_ui_kit::HeaderContribution::default();
                header.status("ready");
                header
            }),
        );
        let pane = ws.focused_pane(tab);
        let terminal = ws.pane_header(pane, PaneKind::Terminal, window, cx);
        assert_eq!(terminal.items.len(), 1);
        let sftp = ws.pane_header(pane, PaneKind::Sftp, window, cx);
        assert!(sftp.items.is_empty());

        let expected: gpui::Hsla = ws.theme.read(cx).theme().terminal.background;
        let surface = ws.pane_surface(PaneKind::Terminal, true, cx);
        assert_eq!(surface.l, expected.l);
        assert_eq!(surface.h, expected.h);
        assert_eq!(surface.s, expected.s);
    });
}

#[gpui::test]
fn snippets_terminal_commands_dispatch_through_workspace_host_policy(cx: &mut TestAppContext) {
    use crate::command_test_support::{focused_pane, on_pane, public_id};

    let (fixture, cx) = Fixture::new(cx);
    install(&fixture, cx, &["blocked", "allowed"], &["blocked"]);
    cx.cx.update(|cx| {
        cx.update_global::<Commands, _>(|commands, _| {
            for (id, result) in [
                (
                    CommandId::new("snippets::Run"),
                    serde_json::json!({"run": "test-run"}),
                ),
                (CommandId::new("snippets::Insert"), serde_json::Value::Null),
            ] {
                let result_schema = if id.action_name() == "snippets::Run" {
                    ResultSchema::object([("run", ResultSchema::string())])
                } else {
                    ResultSchema::none()
                };
                let descriptor = CommandDescriptor::new(id, id.action_name(), "Snippets")
                    .with_access(Access::Execute)
                    .with_scope(Scope::Terminal)
                    .with_arg(ArgSpec::required(
                        "snippet",
                        ArgKind::String,
                        "Saved snippet id",
                    ))
                    .with_result(result_schema);
                let result = result.clone();
                commands
                    .register(
                        descriptor,
                        std::rc::Rc::new(move |_, _| gpui::Task::ready(Ok(result.clone()))),
                    )
                    .unwrap();
            }
        });
    });

    open_terminal(&fixture, cx);
    let local_pane = focused_pane(&fixture, cx);
    let local_target = on_pane(&public_id(&fixture, cx, local_pane));

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab("blocked".into(), window, cx)
    });
    fixture.wait(cx, "the blocked SSH pane", |ws, _| {
        ws.panes.ssh_links().count() == 1
    });
    let blocked_pane = focused_pane(&fixture, cx);
    let blocked_target = on_pane(&public_id(&fixture, cx, blocked_pane));

    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_ssh_tab("allowed".into(), window, cx)
    });
    fixture.wait(cx, "the allowed SSH pane", |ws, _| {
        ws.panes.ssh_links().count() == 2
    });
    let allowed_pane = focused_pane(&fixture, cx);
    let allowed_target = on_pane(&public_id(&fixture, cx, allowed_pane));

    for (id, success) in [
        (
            CommandId::new("snippets::Run"),
            serde_json::json!({"run": "test-run"}),
        ),
        (CommandId::new("snippets::Insert"), serde_json::Value::Null),
    ] {
        let args = serde_json::json!({"snippet": "test"});
        let error = run(
            cx,
            id,
            args.clone(),
            Actor::Automation,
            blocked_target.clone(),
        )
        .unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Denied, "{id}");
        assert_eq!(
            run(
                cx,
                id,
                args.clone(),
                Actor::Automation,
                allowed_target.clone(),
            )
            .unwrap(),
            success,
            "{id} on allowed SSH host"
        );
        assert_eq!(
            run(cx, id, args, Actor::Automation, local_target.clone()).unwrap(),
            success,
            "{id} on local terminal"
        );
    }
}

#[gpui::test]
fn another_window_deleting_the_held_space_moves_this_window_on_with_a_toast(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = Fixture::new(cx);
    let held = fixture
        .workspace
        .read_with(cx, |ws, _| ws.shared.base.as_ref().map(|base| base.id))
        .expect("the window holds a Space");
    let other = labonair_terminal_host::client::HostClient::new(
        fixture.dirs.data.clone(),
        labonair_terminal_host::protocol::Hello::current("other-window", None),
    );
    other.observe().unwrap();
    other
        .workspace_claim(
            labonair_workspace_storage::WorkspaceInstanceId::new(),
            false,
        )
        .unwrap();

    other.workspace_delete_space(held).unwrap();

    fixture.wait(cx, "the window to leave the deleted Space", |ws, _| {
        ws.shared.base.as_ref().is_some_and(|base| base.id != held)
    });
    let toasts = cx.update(|_, cx| {
        labonair_notifications::notification_center(cx)
            .read(cx)
            .snapshots()
    });
    assert!(
        toasts.iter().any(|n| n.title.as_ref() == "Space removed"),
        "{toasts:?}"
    );
}

#[gpui::test]
fn the_spaces_picker_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (fixture, cx) = Fixture::new(cx);
    fixture.workspace.update_in(cx, |ws, window, cx| {
        ws.open_space_picker(
            gpui::point(gpui::px(100.0), gpui::px(40.0)),
            crate::spaces_ui::SpacePickerMode::List,
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let root_focused = |cx: &mut gpui::VisualTestContext| {
        fixture.workspace.update_in(cx, |ws, window, _| {
            ws.spaces_ui.picker_focus.is_focused(window)
        })
    };
    assert!(root_focused(cx), "opening the picker focuses it");

    cx.simulate_keystrokes("down");
    assert!(!root_focused(cx), "Down moves onto the first row");

    cx.simulate_keystrokes("right");
    fixture.workspace.read_with(cx, |ws, _| {
        assert!(
            ws.spaces_ui.actions_menu.mounted().is_some(),
            "Right opens the Space actions menu"
        );
    });
    let menu_focused = fixture.workspace.update_in(cx, |ws, window, _| {
        ws.spaces_ui.menu_focus.is_focused(window)
    });
    assert!(menu_focused, "the open menu holds the keyboard focus");

    cx.simulate_keystrokes("escape");
    fixture.workspace.read_with(cx, |ws, _| {
        assert!(
            !ws.spaces_ui.actions_menu.is_open(),
            "Escape closes the menu"
        );
        assert!(ws.spaces_ui.picker.is_open(), "Escape closes only the menu");
        assert!(ws.spaces_ui.picker_refocus, "focus returns to the picker");
    });
}
