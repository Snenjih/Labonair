// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Language servers started for opened files, and the project trust that gates them.

use super::*;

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
