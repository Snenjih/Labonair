// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::host_form::{host_icon, AuthMethod, FormTab, HostForm};
use super::host_list::HostSort;
use super::import_export::{conflict_label, cycle_conflict};
use super::*;
use crate::theme::ThemeStore;
use gpui::{AppContext, TestAppContext, WindowAppearance};
use labonair_commands::{CommandServices, Commands, HostAccessSource};
use labonair_commands_core::{
    Actor, CommandErrorCode, CommandId, CommandResult, CommandTarget, HostAccess,
};
use labonair_hosts::store::HostCreateRequest;
use labonair_ssh::{ImportConflict, SshConfigEntry, SshTestResult};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc, time::Duration};

struct UnrestrictedHostAccess;

impl HostAccessSource for UnrestrictedHostAccess {
    fn snapshot(&self, _cx: &gpui::App) -> gpui::Task<Result<HostAccess, String>> {
        gpui::Task::ready(Ok(HostAccess::unrestricted()))
    }
}

struct TestSshServices;

impl SshConnectionTester for TestSshServices {
    fn test<'a>(
        &'a self,
        _host_id: String,
        _passphrase: Option<String>,
        _password_override: Option<String>,
        _connect_timeout_secs: Option<u64>,
    ) -> labonair_ssh::BoxFuture<'a, Result<SshTestResult, labonair_errors::LabonairError>> {
        Box::pin(async { Ok(SshTestResult::Success) })
    }
}

impl SshConfigService for TestSshServices {
    fn parse<'a>(&'a self) -> labonair_ssh::BoxFuture<'a, Result<Vec<SshConfigEntry>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn import<'a>(
        &'a self,
        _entries: Vec<SshConfigEntry>,
        _conflict: ImportConflict,
    ) -> labonair_ssh::BoxFuture<'a, Result<Vec<String>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn export<'a>(
        &'a self,
        _host_ids: Vec<String>,
    ) -> labonair_ssh::BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok(String::new()) })
    }

    fn write_export<'a>(
        &'a self,
        _block: String,
        _append: bool,
    ) -> labonair_ssh::BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok(String::new()) })
    }
}

fn make(cx: &mut TestAppContext) -> (tokio::runtime::Runtime, Entity<HostManagerView>) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let handle = rt.handle().clone();
    let dir = std::env::temp_dir().join(format!("labonair-hm-{}", uuid::Uuid::new_v4()));
    let connection = labonair_persistence::initialize_database(dir.clone()).unwrap();
    let database = Database(std::sync::Arc::new(std::sync::Mutex::new(connection)));
    let secrets = std::sync::Arc::new(SecretsState::new(dir.clone()));
    let ssh_service = std::sync::Arc::new(TestSshServices);
    let view = cx.update(|cx| {
        labonair_notifications::init(cx);
        let theme = cx.new(|_| ThemeStore::new(WindowAppearance::Dark));
        cx.new(|cx| {
            HostManagerView::new(
                HostManagerServices {
                    database,
                    secrets,
                    data_dir: dir.clone(),
                    ssh_tester: ssh_service.clone(),
                    ssh_config: ssh_service,
                },
                handle,
                theme,
                cx,
            )
        })
    });
    (rt, view)
}

fn start_management_command(
    cx: &mut TestAppContext,
    view: Entity<HostManagerView>,
    id: CommandId,
    args: Value,
    actor: Actor,
) -> Rc<RefCell<Option<CommandResult>>> {
    let output = Rc::new(RefCell::new(None));
    let output_task = output.clone();
    cx.update(|app| {
        let mut commands = Commands::default();
        crate::command_provider::register_management_commands(&mut commands, view)
            .expect("Hosts manager commands register");
        app.set_global(commands);
        app.set_global(CommandServices {
            host_access: Some(Rc::new(UnrestrictedHostAccess)),
            ..CommandServices::default()
        });
        let task = labonair_commands::dispatch(app, id, args, actor, CommandTarget::default());
        app.spawn(async move |_| *output_task.borrow_mut() = Some(task.await))
            .detach();
    });
    output
}

fn wait_command(
    cx: &mut TestAppContext,
    output: &Rc<RefCell<Option<CommandResult>>>,
) -> CommandResult {
    let started = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(result) = output.borrow_mut().take() {
            return result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "command did not finish"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn create_test_host(
    rt: &tokio::runtime::Runtime,
    view: &Entity<HostManagerView>,
    cx: &mut TestAppContext,
) -> String {
    let (database, secrets) =
        view.read_with(cx, |view, _| (view.database.clone(), view.secrets.clone()));
    rt.block_on(host_store::hosts_create(
        &database,
        &secrets,
        HostCreateRequest {
            name: "Host command test".into(),
            host_address: "127.0.0.1".into(),
            port: 22,
            username: "test".into(),
            auth_method: "password".into(),
            private_key_path: None,
            group_id: None,
            tags: None,
            password: None,
            sudo_password: None,
            default_path_ssh: None,
            default_path_sftp: None,
            pin_to_top: None,
            keep_alive_interval: None,
            keep_alive_tries: None,
            sort_order: None,
            tunnels: None,
            startup_snippet_id: None,
            startup_snippet_mode: None,
            credential_id: None,
            jump_host_id: None,
            notes: None,
            icon: None,
            block_agent_access: None,
        },
    ))
    .expect("persist test host")
    .id
}

#[gpui::test]
fn host_delete_waits_for_the_users_decision(cx: &mut TestAppContext) {
    let (rt, view) = make(cx);
    let host_id = create_test_host(&rt, &view, cx);
    let database = view.read_with(cx, |view, _| view.database.clone());
    assert!(rt
        .block_on(host_store::hosts_get_all(&database))
        .expect("read saved hosts")
        .iter()
        .any(|host| host.id == host_id));
    let output = start_management_command(
        cx,
        view.clone(),
        labonair_hosts::command_ids::HOST_DELETE,
        serde_json::json!({"host": host_id}),
        Actor::User,
    );
    cx.run_until_parked();
    assert!(output.borrow().is_none());
    assert!(view.read_with(cx, |view, _| view.confirm.is_some()));

    view.update(cx, |view, _| {
        assert!(view.resolve_command_decision(labonair_commands_core::Decision::Confirmed));
    });
    assert!(wait_command(cx, &output).is_ok());
    assert!(!rt
        .block_on(host_store::hosts_get_all(&database))
        .expect("read saved hosts")
        .iter()
        .any(|host| host.id == host_id));
}

#[gpui::test]
fn host_delete_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    let output = start_management_command(
        cx,
        view,
        labonair_hosts::command_ids::HOST_DELETE,
        serde_json::json!({"host": "host-id"}),
        Actor::Automation,
    );
    let error = wait_command(cx, &output).unwrap_err();
    assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
}

#[gpui::test]
fn host_duplicate_of_an_unknown_host_is_no_target(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    let output = start_management_command(
        cx,
        view,
        labonair_hosts::command_ids::HOST_DUPLICATE,
        serde_json::json!({"host": "missing-host"}),
        Actor::User,
    );
    let error = wait_command(cx, &output).unwrap_err();
    assert_eq!(error.code, CommandErrorCode::NoTarget);
}

#[gpui::test]
fn tracks_per_host_connection_status(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.status_of("h1"), HostStatus::Disconnected);
            v.set_status("h1", HostStatus::Connecting, cx);
            v.set_status("h1", HostStatus::Connected, cx);
            v.set_status("h2", HostStatus::Failed, cx);
            assert_eq!(v.status_of("h1"), HostStatus::Connected);
            assert_eq!(v.status_of("h2"), HostStatus::Failed);
        });
    });
}

#[gpui::test]
fn saved_forwards_and_conflicts_come_from_the_catalog(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
            view.update(cx, |v, _cx| {
                let tunnels = Some(
                    r#"[{"id":"t","type":"local","listen_port":8080,"target_host":"db","target_port":1}]"#
                        .to_string(),
                );
                let mut a = host_stub("a", "A");
                a.tunnels = tunnels.clone();
                let mut b = host_stub("b", "B");
                b.tunnels = tunnels;
                v.hosts = vec![a, b];
                let saved = v.saved_forwards("a");
                assert_eq!(saved.len(), 1);
                assert!(v.saved_forwards("missing").is_empty());
                let conflicts =
                    labonair_forwards::listen_conflicts(&v.all_host_forwards(), "a", &saved[0]);
                assert_eq!(conflicts.len(), 1);
            });
        });
}

#[gpui::test]
fn route_labels_are_outermost_first_and_stop_at_cycles(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
        view.update(cx, |v, _cx| {
            let mut a = host_stub("a", "A");
            let mut b = host_stub("b", "B");
            let mut c = host_stub("c", "C");
            c.jump_host_id = Some("b".into());
            b.jump_host_id = Some("a".into());
            v.hosts = vec![a.clone(), b.clone(), c];
            assert_eq!(v.route_labels("c"), vec!["A", "B"]);
            assert!(v.route_labels("a").is_empty());
            a.jump_host_id = Some("c".into());
            v.hosts[0] = a;
            assert_eq!(v.route_labels("c").len(), 2);
        });
    });
}

#[gpui::test]
fn picker_rows_are_canonical_and_recent_rows_keep_owner_order(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
        view.update(cx, |v, _cx| {
            let mut recent = host_stub("recent", "Recent");
            recent.last_connected_at = Some(20);
            recent.host_address = "recent.example".into();
            recent.username = "deploy".into();

            let mut older = host_stub("older", "Older");
            older.last_connected_at = Some(10);
            older.host_address = "older.example".into();

            v.hosts = vec![older, recent];

            assert_eq!(v.picker_rows()[1].subtitle, "deploy@recent.example:22");
            assert_eq!(
                v.recent_picker_rows(2)
                    .into_iter()
                    .map(|row| row.id)
                    .collect::<Vec<_>>(),
                vec!["recent", "older"]
            );
        });
    });
}

#[gpui::test]
fn host_form_prefills_from_an_existing_host(cx: &mut TestAppContext) {
    let (_rt, _view) = make(cx);
    let host = Host {
        id: "h".into(),
        name: "Web".into(),
        host_address: "example.com".into(),
        port: 2222,
        username: "deploy".into(),
        auth_method: "key".into(),
        private_key_path: Some("/k".into()),
        group_id: None,
        tags: Some("prod".into()),
        created_at: 0,
        last_connected_at: None,
        default_path_ssh: Some("/srv".into()),
        default_path_sftp: None,
        pin_to_top: false,
        sudo_password_set: false,
        keep_alive_interval: None,
        keep_alive_tries: None,
        sort_order: 0,
        tunnels: None,
        startup_snippet_id: None,
        startup_snippet_mode: None,
        credential_id: None,
        jump_host_id: None,
        notes: None,
        icon: None,
        block_agent_access: false,
    };
    let form = HostForm::from_host(&host);
    assert_eq!(form.name, "Web");
    assert_eq!(form.port, "2222");
    assert_eq!(form.auth, AuthMethod::Key);
    assert_eq!(form.key_path, "/k");
    assert_eq!(form.default_path, "/srv");
    assert_eq!(form.editing_id.as_deref(), Some("h"));
    assert!(form.jump_host.is_none());
    assert!(form.forwards.is_empty());
}

#[test]
fn host_form_prefills_and_serializes_the_block_e_fields() {
    let mut host = host_stub("h", "Box");
    host.auth_method = "credential".into();
    host.default_path_sftp = Some("/var/www".into());
    host.keep_alive_interval = Some(30);
    host.keep_alive_tries = Some(5);
    host.notes = Some("prod runbook".into());
    host.pin_to_top = true;
    host.sudo_password_set = true;

    let form = HostForm::from_host(&host);
    assert_eq!(form.auth, AuthMethod::Credential);
    assert_eq!(form.default_path_sftp, "/var/www");
    assert_eq!(form.keep_alive_interval, "30");
    assert_eq!(form.keep_alive_tries, "5");
    assert_eq!(form.notes, "prod runbook");
    assert!(form.pin_to_top);
    assert!(form.sudo_password_set);
    assert!(form.sudo_password.is_empty());

    assert_eq!(AuthMethod::from_str("credential"), AuthMethod::Credential);
    assert_eq!(AuthMethod::Credential.as_str(), "credential");
}

pub(super) fn host_stub(id: &str, name: &str) -> Host {
    Host {
        id: id.into(),
        name: name.into(),
        host_address: "h.example".into(),
        port: 22,
        username: "u".into(),
        auth_method: "password".into(),
        private_key_path: None,
        group_id: None,
        tags: None,
        created_at: 0,
        last_connected_at: None,
        default_path_ssh: None,
        default_path_sftp: None,
        pin_to_top: false,
        sudo_password_set: false,
        keep_alive_interval: None,
        keep_alive_tries: None,
        sort_order: 0,
        tunnels: None,
        startup_snippet_id: None,
        startup_snippet_mode: None,
        credential_id: None,
        jump_host_id: None,
        notes: None,
        icon: None,
        block_agent_access: false,
    }
}

#[test]
fn tunnel_column_loads_as_saved_forwards_and_round_trips() {
    let raw = Some(
            r#"[{"id":"keep","type":"local","listen_port":8080,"target_host":"db.internal","target_port":5432}]"#
                .to_string(),
        );
    let forwards = parse_saved(&raw);
    assert_eq!(forwards.len(), 1);
    assert_eq!(forwards[0].listen_port, 8080);
    assert_eq!(forwards[0].target_host, "db.internal");
    assert_eq!(parse_saved(&Some(serialize_saved(&forwards))), forwards);
    assert!(parse_saved(&Some("not json".into())).is_empty());
}

#[test]
fn conflict_policy_cycles_skip_overwrite_rename() {
    let c = ImportConflict::Skip;
    let c = cycle_conflict(c);
    assert_eq!(c, ImportConflict::Overwrite);
    let c = cycle_conflict(c);
    assert_eq!(c, ImportConflict::Rename);
    let c = cycle_conflict(c);
    assert_eq!(c, ImportConflict::Skip);
    assert_eq!(conflict_label(ImportConflict::Overwrite), "overwrite");
}

#[gpui::test]
fn export_dialog_preselects_all_known_hosts(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.hosts = vec![host_stub("a", "Alpha"), host_stub("b", "Beta")];
            v.open_export(cx);
            let sel = &v.export.as_ref().unwrap().selected;
            assert_eq!(sel.len(), 2);
            assert!(sel.contains("a") && sel.contains("b"));
            assert_eq!(v.export_selected_ids().len(), 2);
        });
    });
}

#[test]
fn from_host_keeps_the_jump_host_id_and_never_points_at_self() {
    let mut target = host_stub("a", "Alpha");
    target.jump_host_id = Some("b".into());
    target.tunnels = Some(
        r#"[{"id":"t","type":"local","listen_port":2201,"target_host":"web","target_port":80}]"#
            .into(),
    );
    let form = HostForm::from_host(&target);
    assert_eq!(form.jump_host.as_deref(), Some("b"));
    assert_eq!(form.forwards.len(), 1);
    assert_eq!(form.forwards[0].listen_port, 2201);

    let mut loopy = host_stub("a", "Alpha");
    loopy.jump_host_id = Some("a".into());
    let form = HostForm::from_host(&loopy);
    assert!(form.jump_host.is_none());
}

#[test]
fn quick_connect_target_parses_user_at_host_port() {
    let hm_search = |s: &str| {
        let parsed = {
            let s = s.trim();
            s.split_once('@').and_then(|(u, rest)| {
                if u.is_empty() {
                    return None;
                }
                let (h, p) = match rest.split_once(':') {
                    Some((h, p)) => (h, p.parse::<u16>().ok()?),
                    None => (rest, 22),
                };
                (!h.is_empty()).then(|| (u.to_string(), h.to_string(), p))
            })
        };
        parsed
    };
    assert_eq!(
        hm_search("deploy@web.example:2222"),
        Some(("deploy".into(), "web.example".into(), 2222))
    );
    assert_eq!(
        hm_search("root@10.0.0.1"),
        Some(("root".into(), "10.0.0.1".into(), 22))
    );
    assert_eq!(hm_search("just-text"), None);
    assert_eq!(hm_search("@host"), None);
}

#[gpui::test]
fn visible_hosts_applies_group_filter_and_sort(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            let mut a = host_stub("a", "Zeta");
            a.group_id = Some("g1".into());
            let mut b = host_stub("b", "Alpha");
            b.group_id = Some("g1".into());
            let c = host_stub("c", "Mid"); // ungrouped
            v.hosts = vec![a, b, c];

            v.sort = HostSort::NameAsc;
            let all: Vec<_> = v.visible_hosts().into_iter().map(|h| h.name).collect();
            assert_eq!(all, vec!["Alpha", "Mid", "Zeta"]);

            v.group_filter = Some("g1".into());
            let g: Vec<_> = v.visible_hosts().into_iter().map(|h| h.id).collect();
            assert_eq!(g, vec!["b", "a"]); // NameAsc within the group

            v.group_filter = Some(String::new()); // ungrouped only
            let u: Vec<_> = v.visible_hosts().into_iter().map(|h| h.id).collect();
            assert_eq!(u, vec!["c"]);

            v.group_filter = None;
            v.search = "mid".into();
            let s: Vec<_> = v.visible_hosts().into_iter().map(|h| h.id).collect();
            assert_eq!(s, vec!["c"]);
            let _ = cx;
        });
    });
}

#[test]
fn host_form_maps_icon_snippet_and_tab_defaults() {
    let mut h = host_stub("h", "Box");
    h.icon = Some("shield".into());
    h.startup_snippet_id = Some("s1".into());
    h.startup_snippet_mode = Some("inject".into());
    let form = HostForm::from_host(&h);
    assert_eq!(form.icon.as_deref(), Some("shield"));
    assert_eq!(form.snippet_id.as_deref(), Some("s1"));
    assert_eq!(form.snippet_mode, "inject");
    assert_eq!(form.tab, FormTab::General);
    assert!(matches!(host_icon(Some("shield")), IconName::Shield));
    assert!(matches!(host_icon(None), IconName::Server));
}

#[gpui::test]
fn inline_forward_editor_commits_only_valid_drafts(cx: &mut TestAppContext) {
    let (_rt, view) = make(cx);
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.select_host(&host_stub("a", "A"), cx);
            v.add_forward(window, cx);
            assert_eq!(v.forward_editors.len(), 1);
            assert!(v.form.as_ref().unwrap().forwards.is_empty());

            let id = v.forward_editors[0].draft.id().to_string();
            v.edit_forward(&id, cx, |d| {
                d.listen_port = "8080".into();
                d.target_host = "db".into();
            });
            assert!(
                v.form.as_ref().unwrap().forwards.is_empty(),
                "missing target port must not be committed"
            );

            v.edit_forward(&id, cx, |d| d.target_port = "5432".into());
            let forwards = &v.form.as_ref().unwrap().forwards;
            assert_eq!(forwards.len(), 1);
            assert_eq!(
                (forwards[0].listen_port, forwards[0].target_port),
                (8080, 5432)
            );

            v.edit_forward(&id, cx, |d| d.listen_port = "x".into());
            assert_eq!(
                v.form.as_ref().unwrap().forwards[0].listen_port,
                8080,
                "invalid edit keeps the last valid value"
            );

            v.remove_forward(&id, cx);
            assert!(v.forward_editors.is_empty());
            assert!(v.form.as_ref().unwrap().forwards.is_empty());
        });
    });
}
