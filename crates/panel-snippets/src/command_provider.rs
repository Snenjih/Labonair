// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippets commands and their view-owned execution.

use std::{collections::HashMap, rc::Rc};

use gpui::{AppContext as _, Entity, Task};
use labonair_commands::{
    decision_channel, Actor, CommandError, CommandRegistryError, Commands, Decision, Handler,
};
use labonair_hosts::store as host_store;
use labonair_snippets::{command_ids, command_provider, store as snippet_store};
use labonair_ui_kit::ConfirmPrompt;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::{command_run::CommandRunRequest, ExecMode, SnippetsView};

pub fn register_commands(
    commands: &mut Commands,
    view: &Entity<SnippetsView>,
) -> Result<(), CommandRegistryError> {
    for descriptor in command_provider::command_descriptors() {
        let view = view.clone();
        let handler = match descriptor.id {
            id if id == command_ids::RUN => run_handler(view, false),
            id if id == command_ids::INSERT => run_handler(view, true),
            id if id == command_ids::DUPLICATE => duplicate_handler(view),
            id if id == command_ids::DELETE => delete_handler(view, false),
            id if id == command_ids::DELETE_GROUP => delete_handler(view, true),
            id if id == command_ids::CANCEL_RUN => cancel_handler(view),
            _ => continue,
        };
        commands.register(descriptor, handler)?;
    }
    Ok(())
}

fn required_string(args: &Value, name: &str) -> Result<String, CommandError> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| CommandError::bad_args(format!("`{name}` is required")))
}

fn parse_vars(args: &Value) -> Result<HashMap<String, String>, CommandError> {
    let Some(value) = args.get("vars") else {
        return Ok(HashMap::new());
    };
    let Some(object) = value.as_object() else {
        return Err(CommandError::bad_args(
            "`vars` must be an object of strings",
        ));
    };
    object
        .iter()
        .map(|(key, value)| {
            value
                .as_str()
                .map(|value| (key.clone(), value.to_string()))
                .ok_or_else(|| CommandError::bad_args("`vars` values must be strings"))
        })
        .collect()
}

fn run_handler(view: Entity<SnippetsView>, insert: bool) -> Handler {
    Rc::new(move |call, cx| {
        let snippet_id = match required_string(&call.args, "snippet") {
            Ok(id) => id,
            Err(error) => return Task::ready(Err(error)),
        };
        let supplied_vars = match parse_vars(&call.args) {
            Ok(vars) => vars,
            Err(error) => return Task::ready(Err(error)),
        };
        let actor = call.actor;
        let target_pane = call.target.pane.clone();
        let host_access = call.hosts.clone();
        let window = call.window;
        let mode_override = call
            .args
            .get("mode")
            .and_then(Value::as_str)
            .map(str::to_string);
        let database = view.read(cx).command_database();
        let host_database = database.clone();
        let runtime = view.read(cx).command_runtime();
        let owner = view.clone();

        cx.spawn(async move |cx| {
            let database_for_snippets = database.clone();
            let rows = runtime
                .spawn(async move { snippet_store::snippets_get_all(&database_for_snippets).await })
                .await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(|error| CommandError::failed(error.to_string()))?;
            let snippet = rows
                .into_iter()
                .find(|snippet| snippet.id == snippet_id)
                .ok_or_else(|| CommandError::no_target("the snippet does not exist"))?;

            let mode = if insert {
                ExecMode::Inject
            } else {
                match mode_override.as_deref() {
                    Some("terminal") => ExecMode::Terminal,
                    Some("silent") => ExecMode::Silent,
                    Some(_) => {
                        return Err(CommandError::bad_args("invalid snippet execution mode"))
                    }
                    None => ExecMode::from_str(&snippet.default_exec_mode),
                }
            };

            if mode != ExecMode::Inject && snippet.target == "ssh" {
                if let Some(host_id) = snippet.host_id.as_deref() {
                    let database = host_database.clone();
                    let hosts = runtime
                        .spawn(async move { host_store::hosts_get_all(&database).await })
                        .await
                        .map_err(|error| CommandError::failed(error.to_string()))?
                        .map_err(|error| CommandError::failed(error.to_string()))?;
                    if !hosts.iter().any(|host| host.id == host_id) {
                        return Err(CommandError::no_target(
                            "the snippet's SSH host does not exist",
                        ));
                    }
                    if actor == Actor::Automation && !host_access.allows(host_id) {
                        return Err(CommandError::denied(
                            "automation is not allowed to use the snippet's SSH host",
                        ));
                    }
                } else if actor == Actor::Automation {
                    return Err(CommandError::bad_args(
                        "an SSH snippet needs a saved host for automation",
                    ));
                }
            }

            let (completion, receiver) = oneshot::channel();
            let started = cx
                .update(|cx| match window {
                    Some(window) => cx
                        .update_window(window, |_, window, cx| {
                            owner.update(cx, |view, cx| {
                                view.start_command_run(
                                    CommandRunRequest {
                                        snippet,
                                        mode,
                                        supplied_vars,
                                        actor,
                                        target_pane,
                                        completion: Some(completion),
                                    },
                                    Some(window),
                                    cx,
                                )
                            })
                        })
                        .map_err(|_| CommandError::unavailable("the window is gone")),
                    None => Ok(owner.update(cx, |view, cx| {
                        view.start_command_run(
                            CommandRunRequest {
                                snippet,
                                mode,
                                supplied_vars,
                                actor,
                                target_pane,
                                completion: Some(completion),
                            },
                            None,
                            cx,
                        )
                    })),
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))??;
            match started {
                Some(result) => result,
                None => receiver.await.unwrap_or_else(|_| {
                    Err(CommandError::unavailable(
                        "the Snippets panel closed before the run completed",
                    ))
                }),
            }
        })
    })
}

fn duplicate_handler(view: Entity<SnippetsView>) -> Handler {
    Rc::new(move |call, cx| {
        let snippet_id = match required_string(&call.args, "snippet") {
            Ok(id) => id,
            Err(error) => return Task::ready(Err(error)),
        };
        let database = view.read(cx).command_database();
        let query_database = database.clone();
        let runtime = view.read(cx).command_runtime();
        let owner = view.clone();
        cx.spawn(async move |cx| {
            let rows = runtime
                .spawn(async move { snippet_store::snippets_get_all(&query_database).await })
                .await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(|error| CommandError::failed(error.to_string()))?;
            let snippet = rows
                .into_iter()
                .find(|snippet| snippet.id == snippet_id)
                .ok_or_else(|| CommandError::no_target("the snippet does not exist"))?;
            let duplicate = runtime
                .spawn(async move {
                    snippet_store::snippets_create(
                        &database,
                        snippet_store::NewSnippet {
                            name: format!("{} (copy)", snippet.name),
                            command: snippet.command,
                            target: snippet.target,
                            description: snippet.description,
                            host_id: snippet.host_id,
                            default_exec_mode: Some(snippet.default_exec_mode),
                            working_dir: snippet.working_dir,
                            group_id: snippet.group_id,
                            tags: snippet.tags,
                            sort_order: Some(snippet.sort_order + 1),
                        },
                    )
                    .await
                })
                .await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(|error| CommandError::failed(error.to_string()))?;
            cx.update(|cx| owner.update(cx, |view, cx| view.reload(cx)))
                .map_err(|_| CommandError::unavailable("the Snippets panel is gone"))?;
            Ok(json!({"snippet": duplicate.id}))
        })
    })
}

fn delete_handler(view: Entity<SnippetsView>, delete_group: bool) -> Handler {
    Rc::new(move |call, cx| {
        let name = if delete_group { "group" } else { "snippet" };
        let id = match required_string(&call.args, name) {
            Ok(id) => id,
            Err(error) => return Task::ready(Err(error)),
        };
        let actor = call.actor;
        let force = call.force;
        let database = view.read(cx).command_database();
        let runtime = view.read(cx).command_runtime();
        let owner = view.clone();
        cx.spawn(async move |cx| {
            if delete_group {
                let database = database.clone();
                let groups = runtime
                    .spawn(async move { snippet_store::snippet_groups_get_all(&database).await })
                    .await
                    .map_err(|error| CommandError::failed(error.to_string()))?
                    .map_err(|error| CommandError::failed(error.to_string()))?;
                if !groups.iter().any(|group| group.id == id) {
                    return Err(CommandError::no_target("the snippet group does not exist"));
                }
            } else {
                let database = database.clone();
                let snippets = runtime
                    .spawn(async move { snippet_store::snippets_get_all(&database).await })
                    .await
                    .map_err(|error| CommandError::failed(error.to_string()))?
                    .map_err(|error| CommandError::failed(error.to_string()))?;
                if !snippets.iter().any(|snippet| snippet.id == id) {
                    return Err(CommandError::no_target("the snippet does not exist"));
                }
            }

            let confirm = if delete_group {
                ConfirmPrompt::destructive(
                    "Delete snippet group?",
                    "The group will be deleted, and its snippets will move to Other.",
                    "Delete Group",
                )
            } else {
                ConfirmPrompt::destructive(
                    "Delete snippet?",
                    "This saved snippet will be deleted.",
                    "Delete Snippet",
                )
            };
            if actor == Actor::Automation {
                if !force {
                    return Err(CommandError::confirmation_required(
                        "deleting snippets requires confirmation; pass `force: true` to proceed",
                    ));
                }
            } else {
                let (reply, receiver) = decision_channel();
                cx.update(|cx| {
                    owner.update(cx, |view, cx| view.request_confirmation(confirm, reply, cx))
                })
                .map_err(|_| CommandError::unavailable("the Snippets panel is gone"))?;
                if receiver.await != Decision::Confirmed {
                    return Err(CommandError::cancelled());
                }
            }

            let database_for_delete = database.clone();
            let result = runtime
                .spawn(async move {
                    if delete_group {
                        snippet_store::snippet_groups_delete(&database_for_delete, id).await
                    } else {
                        snippet_store::snippets_delete(&database_for_delete, id).await
                    }
                })
                .await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(|error| CommandError::failed(error.to_string()));
            result?;
            cx.update(|cx| owner.update(cx, |view, cx| view.reload(cx)))
                .map_err(|_| CommandError::unavailable("the Snippets panel is gone"))?;
            Ok(Value::Null)
        })
    })
}

fn cancel_handler(view: Entity<SnippetsView>) -> Handler {
    Rc::new(move |call, cx| {
        let run_id = match required_string(&call.args, "run") {
            Ok(id) => id,
            Err(error) => return Task::ready(Err(error)),
        };
        if !view.read(cx).running_run(&run_id) {
            return Task::ready(Err(CommandError::no_target(
                "the snippet run is not active",
            )));
        }
        let (local_runs, ssh_executor) = view.read(cx).cancel_handles();
        cx.spawn(async move |_| match local_runs.cancel(&run_id).await {
            Ok(Some(_)) => Ok(Value::Null),
            Ok(None) => ssh_executor
                .cancel(run_id)
                .await
                .map(|()| Value::Null)
                .map_err(CommandError::failed),
            Err(error) => Err(CommandError::failed(error)),
        })
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashSet,
        sync::{Arc, Mutex},
        thread,
        time::{Duration, Instant},
    };

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::test_support::{FakeHostAccess, FakeResolver};
    use labonair_commands::{
        dispatch, Actor, CommandErrorCode, CommandId, CommandResult, CommandServices,
        CommandTarget, Commands, HostAccess,
    };
    use labonair_persistence::Database;
    use labonair_snippets::store::{self, NewSnippet};

    use super::*;

    struct IdleSshExecutor;

    impl labonair_snippets::exec::SshCommandExecutor for IdleSshExecutor {
        fn execute(
            &self,
            _run_id: String,
            _session_id: String,
            _command: String,
            _sink: labonair_snippets::exec::SnippetRunEventSink,
        ) -> labonair_snippets::exec::ExecutionFuture {
            Box::pin(async { Ok(()) })
        }

        fn cancel(&self, _run_id: String) -> labonair_snippets::exec::ExecutionFuture {
            Box::pin(async { Ok(()) })
        }
    }

    struct SnippetFixture {
        view: Entity<SnippetsView>,
        runtime: tokio::runtime::Runtime,
        database: Database,
        injected: Arc<Mutex<Vec<(String, String)>>>,
    }

    fn setup(cx: &mut TestAppContext, pane_host: Option<&str>, blocked: bool) -> SnippetFixture {
        setup_with_blocked_host(cx, pane_host, if blocked { pane_host } else { None })
    }

    fn setup_with_blocked_host(
        cx: &mut TestAppContext,
        pane_host: Option<&str>,
        blocked_host: Option<&str>,
    ) -> SnippetFixture {
        let runtime = tokio::runtime::Runtime::new().expect("test runtime");
        let connection = labonair_persistence::initialize_in_memory_database().expect("database");
        let database = Database(std::sync::Arc::new(std::sync::Mutex::new(connection)));
        let known_hosts = pane_host
            .into_iter()
            .chain(blocked_host)
            .collect::<HashSet<_>>();
        for host in &known_hosts {
            database
                .0
                .lock()
                .expect("database lock")
                .execute(
                    "INSERT INTO hosts (id, name, host_address, username, created_at) VALUES (?1, ?1, 'host', 'user', 0)",
                    [host],
                )
                .expect("test host inserted");
        }
        let mut main_window = None;
        let injected = Arc::new(Mutex::new(Vec::new()));
        let injected_host = injected.clone();
        let (view, _) = cx.add_window_view(|window, cx| {
            main_window = Some(window.window_handle());
            let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
            SnippetsView::new(
                database.clone(),
                runtime.handle().clone(),
                theme,
                labonair_snippets_host::SnippetExecutionHost::new(
                    move |pane, command, _| {
                        injected_host
                            .lock()
                            .expect("injection record")
                            .push((pane.to_string(), command.to_string()));
                        Ok(())
                    },
                    |_, _, _, _| Some("tab:local-test".into()),
                    |_, _, _, _| Some("tab:ssh-test".into()),
                    |_, _| None,
                ),
                Arc::new(IdleSshExecutor),
                cx,
            )
        });
        cx.update(|cx| {
            let mut commands = Commands::default();
            register_commands(&mut commands, &view).expect("snippet commands");
            cx.set_global(commands);
            let known_hosts = known_hosts
                .iter()
                .map(|host| (*host).to_string())
                .collect::<Vec<_>>();
            let blocked_hosts = blocked_host
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>();
            let host_access = if known_hosts.is_empty() {
                HostAccess::unrestricted()
            } else {
                HostAccess::restricted(known_hosts, blocked_hosts)
            };
            cx.set_global(CommandServices {
                resolver: Some(FakeResolver::with_pane(
                    "pane:test",
                    pane_host.into_iter().map(str::to_string),
                )),
                host_access: Some(FakeHostAccess::new(Ok(host_access))),
                main_window,
                ..Default::default()
            });
        });
        SnippetFixture {
            view,
            runtime,
            database,
            injected,
        }
    }

    fn create_snippet(
        runtime: &tokio::runtime::Runtime,
        database: &Database,
        id: &str,
        mode: &str,
    ) -> labonair_snippets::CommandSnippet {
        runtime
            .block_on(store::snippets_create(
                database,
                NewSnippet {
                    name: id.into(),
                    command: "true".into(),
                    target: "local".into(),
                    description: None,
                    host_id: None,
                    default_exec_mode: Some(mode.into()),
                    working_dir: None,
                    group_id: None,
                    tags: None,
                    sort_order: Some(0),
                },
            ))
            .expect("snippet created")
    }

    fn create_ssh_snippet(
        runtime: &tokio::runtime::Runtime,
        database: &Database,
        id: &str,
        host_id: &str,
    ) -> labonair_snippets::CommandSnippet {
        let snippet = create_snippet(runtime, database, id, "terminal");
        runtime
            .block_on(store::snippets_update(
                database,
                snippet.id.clone(),
                labonair_snippets::store::SnippetPatch {
                    target: Some("ssh".into()),
                    host_id: Some(host_id.into()),
                    ..Default::default()
                },
            ))
            .expect("SSH snippet updated");
        snippet
    }

    fn start(
        cx: &mut TestAppContext,
        id: CommandId,
        args: Value,
        actor: Actor,
    ) -> Arc<Mutex<Option<CommandResult>>> {
        let result = Arc::new(Mutex::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, actor, CommandTarget::default());
            cx.spawn(async move |_| {
                *output.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        result
    }

    fn finish(
        cx: &mut TestAppContext,
        result: &Arc<Mutex<Option<CommandResult>>>,
    ) -> CommandResult {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.lock().expect("command result").take() {
                return result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "command did not finish"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn run(cx: &mut TestAppContext, id: CommandId, args: Value, actor: Actor) -> CommandResult {
        let result = start(cx, id, args, actor);
        finish(cx, &result)
    }

    #[gpui::test]
    fn snippets_run_on_a_blocked_ssh_pane_is_denied_for_automation(cx: &mut TestAppContext) {
        let fixture = setup(cx, Some("blocked-host"), true);
        let snippet = create_ssh_snippet(
            &fixture.runtime,
            &fixture.database,
            "blocked",
            "blocked-host",
        );
        let error = run(
            cx,
            command_ids::RUN,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect_err("blocked SSH pane must deny automation");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn snippets_run_on_a_blocked_saved_ssh_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let fixture = setup_with_blocked_host(cx, None, Some("blocked-host"));
        let snippet = create_ssh_snippet(
            &fixture.runtime,
            &fixture.database,
            "blocked",
            "blocked-host",
        );
        let error = run(
            cx,
            command_ids::RUN,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect_err("blocked saved host must deny automation");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn snippets_run_on_a_free_saved_ssh_host_returns_the_run_id(cx: &mut TestAppContext) {
        let fixture = setup(cx, Some("allowed-host"), false);
        let snippet = create_ssh_snippet(
            &fixture.runtime,
            &fixture.database,
            "allowed",
            "allowed-host",
        );
        let result = run(
            cx,
            command_ids::RUN,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect("allowed SSH snippet starts");
        let run = result
            .get("run")
            .and_then(Value::as_str)
            .expect("run id result");
        assert_eq!(run, "tab:ssh-test");
    }

    #[gpui::test]
    fn snippets_run_on_a_local_terminal_returns_the_run_id(cx: &mut TestAppContext) {
        let fixture = setup(cx, None, false);
        let snippet = create_snippet(&fixture.runtime, &fixture.database, "local", "terminal");
        let result = run(
            cx,
            command_ids::RUN,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect("local snippet starts");
        let run = result
            .get("run")
            .and_then(Value::as_str)
            .expect("run id result");
        assert_eq!(run, "tab:local-test");
    }

    #[gpui::test]
    fn snippets_insert_uses_the_resolved_terminal_pane(cx: &mut TestAppContext) {
        let fixture = setup(cx, None, false);
        let snippet = create_snippet(&fixture.runtime, &fixture.database, "insert", "silent");
        let result = run(
            cx,
            command_ids::INSERT,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect("snippet inserts into the resolved terminal");
        assert_eq!(result, Value::Null);
        assert_eq!(
            fixture
                .injected
                .lock()
                .expect("injection record")
                .as_slice(),
            [("pane:test".into(), "true".into())]
        );
    }

    #[gpui::test]
    fn snippets_delete_waits_for_the_users_decision(cx: &mut TestAppContext) {
        let fixture = setup(cx, None, false);
        let snippet = create_snippet(&fixture.runtime, &fixture.database, "delete", "silent");
        let result = start(
            cx,
            command_ids::DELETE,
            json!({"snippet": snippet.id}),
            Actor::User,
        );
        let started = Instant::now();
        while !cx.update(|cx| fixture.view.read(cx).has_pending_confirmation()) {
            cx.run_until_parked();
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "delete did not request confirmation"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert!(result.lock().expect("command result").is_none());
        assert_eq!(
            fixture
                .runtime
                .block_on(store::snippets_get_all(&fixture.database))
                .unwrap()
                .len(),
            1
        );
        cx.update(|cx| {
            fixture.view.update(cx, |view, cx| {
                view.answer_confirmation(Decision::Confirmed, cx)
            })
        });
        assert!(finish(cx, &result).is_ok());
        assert!(fixture
            .runtime
            .block_on(store::snippets_get_all(&fixture.database))
            .unwrap()
            .is_empty());
    }

    #[gpui::test]
    fn snippets_delete_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let fixture = setup(cx, None, false);
        let snippet = create_snippet(&fixture.runtime, &fixture.database, "delete", "silent");
        let error = run(
            cx,
            command_ids::DELETE,
            json!({"snippet": snippet.id}),
            Actor::Automation,
        )
        .expect_err("automation must confirm snippet deletion");
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
        assert_eq!(
            fixture
                .runtime
                .block_on(store::snippets_get_all(&fixture.database))
                .unwrap()
                .len(),
            1
        );
    }

    #[gpui::test]
    fn delete_button_opens_the_dialog_and_does_not_delete_immediately(cx: &mut TestAppContext) {
        let fixture = setup(cx, None, false);
        let snippet = create_snippet(&fixture.runtime, &fixture.database, "button", "silent");
        cx.update(|cx| crate::dispatch_delete_button(&snippet.id, cx));
        for _ in 0..100 {
            cx.run_until_parked();
            if cx.update(|cx| fixture.view.read(cx).has_pending_confirmation()) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(cx.update(|cx| fixture.view.read(cx).has_pending_confirmation()));
        assert_eq!(
            fixture
                .runtime
                .block_on(store::snippets_get_all(&fixture.database))
                .unwrap()
                .len(),
            1
        );
    }

    #[gpui::test]
    fn snippets_run_of_an_unknown_snippet_is_no_target(cx: &mut TestAppContext) {
        let _fixture = setup(cx, None, false);
        let error = run(
            cx,
            command_ids::RUN,
            json!({"snippet": "missing"}),
            Actor::Automation,
        )
        .expect_err("unknown snippet");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }
}
