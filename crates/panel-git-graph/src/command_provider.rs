// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git Graph commands.

use std::path::Path;
use std::rc::Rc;

use gpui::{ClipboardItem, Entity, Task};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{CommandDescriptor, CommandError, CommandRegistryError};
use serde_json::Value;

use crate::GitGraphView;

pub use labonair_git::command_provider::{CHERRY_PICK, COPY_HASH, OPEN_COMMIT_DIFF};

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        labonair_git::command_provider::cherry_pick_descriptor(),
        labonair_git::command_provider::copy_hash_descriptor(),
    ]
}

pub fn register_commands(
    commands: &mut Commands,
    graph: &Entity<GitGraphView>,
) -> Result<(), CommandRegistryError> {
    for descriptor in command_descriptors() {
        let id = descriptor.id;
        let graph = graph.downgrade();
        let handler: Handler = match id {
            CHERRY_PICK => Rc::new(move |call, cx| {
                let Some(hash) = string_arg(&call.args, "hash") else {
                    return Task::ready(Err(CommandError::bad_args("`hash` must be a string")));
                };
                if hash.trim().is_empty() {
                    return Task::ready(Err(CommandError::bad_args("`hash` must not be empty")));
                }
                let repo = optional_string(&call.args, "repo");
                let host = optional_string(&call.args, "host");
                graph
                    .update(cx, |graph, cx| {
                        let (root, session) =
                            match command_target(graph, repo.as_deref(), host.as_deref()) {
                                Ok(target) => target,
                                Err(error) => return Task::ready(Err(error)),
                            };
                        let operation = graph.git.cherry_pick(root, hash, session);
                        graph.run_git_op(operation, map_cherry_pick_error, cx)
                    })
                    .unwrap_or_else(|_| {
                        Task::ready(Err(CommandError::unavailable("the Git Graph view is gone")))
                    })
            }),
            COPY_HASH => Rc::new(|call, cx| {
                let Some(hash) = string_arg(&call.args, "hash") else {
                    return Task::ready(Err(CommandError::bad_args("`hash` must be a string")));
                };
                if hash.trim().is_empty() {
                    return Task::ready(Err(CommandError::bad_args("`hash` must not be empty")));
                }
                cx.write_to_clipboard(ClipboardItem::new_string(hash));
                Task::ready(Ok(Value::Null))
            }),
            _ => continue,
        };
        commands.register(descriptor, handler)?;
    }
    Ok(())
}

fn command_target(
    graph: &GitGraphView,
    repo: Option<&str>,
    host: Option<&str>,
) -> Result<(String, Option<String>), CommandError> {
    if repo.is_some_and(|path| !Path::new(path).is_absolute()) {
        return Err(CommandError::bad_args("`repo` must be an absolute path"));
    }
    let root = repo
        .map(str::to_string)
        .or_else(|| graph.repo_path.clone())
        .ok_or_else(|| CommandError::unavailable("no Git repository is open in Git Graph"))?;
    match (&graph.session_id, &graph.host_id, host) {
        (Some(session), Some(host_id), Some(provided)) if host_id == provided => {
            Ok((root, Some(session.clone())))
        }
        (Some(_), Some(_), None) => Err(CommandError::bad_args(
            "`host` is required for a remote Git repository",
        )),
        (Some(_), Some(_), Some(_)) => Err(CommandError::unavailable(
            "the selected repository does not belong to `host`",
        )),
        (Some(_), None, _) => Err(CommandError::unavailable(
            "the active remote Git session has no host identity",
        )),
        (None, _, Some(_)) => Err(CommandError::unavailable(
            "no active remote Git session is available for `host`",
        )),
        (None, _, None) => Ok((root, None)),
    }
}

fn string_arg(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

fn optional_string(args: &Value, name: &str) -> Option<String> {
    args.get(name).and_then(Value::as_str).map(str::to_string)
}

fn map_cherry_pick_error(error: String) -> CommandError {
    let lower = error.to_ascii_lowercase();
    if lower.contains("bad revision")
        || lower.contains("unknown revision")
        || lower.contains("bad object")
        || lower.contains("not a valid object name")
        || lower.contains("reference is not a tree")
    {
        CommandError::no_target(error)
    } else {
        CommandError::failed(error)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::{dispatch, CommandServices, Commands, Handler};
    use labonair_commands_core::{Actor, CommandErrorCode, CommandId, CommandTarget};
    use labonair_git::{CommitInfo, GitFuture, GitGraphService};
    use serde_json::{json, Value};

    use super::*;

    struct FakeGit {
        cherry_picks: Mutex<Vec<(String, String, Option<String>)>>,
        cherry_pick_result: Mutex<Result<(), String>>,
    }

    impl Default for FakeGit {
        fn default() -> Self {
            Self {
                cherry_picks: Mutex::new(Vec::new()),
                cherry_pick_result: Mutex::new(Ok(())),
            }
        }
    }

    impl GitGraphService for FakeGit {
        fn is_repo(&self, _: String, _: Option<String>) -> GitFuture<bool> {
            Box::pin(async { Ok(true) })
        }

        fn repo_root(&self, path: String, _: Option<String>) -> GitFuture<String> {
            Box::pin(async move { Ok(path) })
        }

        fn current_branch(&self, _: String, _: Option<String>) -> GitFuture<String> {
            Box::pin(async { Ok("main".to_string()) })
        }

        fn log(
            &self,
            _: String,
            _: Option<u32>,
            _: bool,
            _: Option<String>,
            _: Option<usize>,
        ) -> GitFuture<Vec<CommitInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn file_log(
            &self,
            _: String,
            _: String,
            _: Option<u32>,
            _: Option<String>,
            _: Option<usize>,
        ) -> GitFuture<Vec<CommitInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn commit_numstat(&self, _: String, _: String, _: Option<String>) -> GitFuture<String> {
            Box::pin(async { Ok(String::new()) })
        }

        fn commit_diff(&self, _: String, _: String, _: Option<String>) -> GitFuture<String> {
            Box::pin(async { Ok(String::new()) })
        }

        fn checkout(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
            Box::pin(async { Ok(()) })
        }

        fn cherry_pick(
            &self,
            path: String,
            hash: String,
            session: Option<String>,
        ) -> GitFuture<()> {
            self.cherry_picks
                .lock()
                .expect("cherry-pick calls")
                .push((path, hash, session));
            let result = self
                .cherry_pick_result
                .lock()
                .expect("cherry-pick result")
                .clone();
            Box::pin(async move { result })
        }

        fn create_branch(
            &self,
            _: String,
            _: String,
            _: Option<String>,
            _: bool,
            _: Option<String>,
        ) -> GitFuture<()> {
            Box::pin(async { Ok(()) })
        }
    }

    fn setup(
        cx: &mut TestAppContext,
        git: Arc<FakeGit>,
    ) -> (gpui::Entity<GitGraphView>, tokio::runtime::Runtime) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test Tokio runtime");
        let graph = cx.update(|cx| {
            let theme =
                cx.new(|_| labonair_theme::store::ThemeStore::new(gpui::WindowAppearance::Dark));
            let graph =
                cx.new(|cx| GitGraphView::new(git.clone(), runtime.handle().clone(), theme, cx));
            graph.update(cx, |graph, _| {
                graph.repo_path = Some("/repo".to_string());
            });
            let mut commands = Commands::default();
            register_commands(&mut commands, &graph).expect("Git Graph commands");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
            graph
        });
        (graph, runtime)
    }

    fn run(
        cx: &mut TestAppContext,
        id: CommandId,
        args: Value,
    ) -> labonair_commands_core::CommandResult {
        let result = Arc::new(Mutex::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, Actor::User, CommandTarget::default());
            cx.spawn(async move |_| {
                *output.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });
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
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn graph_cherry_pick_dispatches_git_cherry_pick(cx: &mut TestAppContext) {
        let git = Arc::new(FakeGit::default());
        let (graph, _runtime) = setup(cx, git.clone());
        cx.update(|cx| {
            graph.update(cx, |graph, cx| {
                graph.dispatch_repo_command(CHERRY_PICK, json!({"hash": "abc123"}), cx);
            });
        });
        let started = Instant::now();
        while git
            .cherry_picks
            .lock()
            .expect("cherry-pick calls")
            .is_empty()
        {
            cx.run_until_parked();
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "Git command did not dispatch"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            git.cherry_picks
                .lock()
                .expect("cherry-pick calls")
                .as_slice(),
            &[("/repo".to_string(), "abc123".to_string(), None)]
        );
    }

    #[gpui::test]
    fn graph_open_commit_diff_dispatches_the_command(cx: &mut TestAppContext) {
        let git = Arc::new(FakeGit::default());
        let (graph, _runtime) = setup(cx, git);
        let captured = Rc::new(RefCell::new(None));
        let slot = captured.clone();
        cx.update(|cx| {
            let mut commands = Commands::default();
            let handler: Handler = Rc::new(move |call, _cx| {
                *slot.borrow_mut() = Some(call.args);
                Task::ready(Ok(Value::Null))
            });
            commands
                .register(
                    labonair_git::command_provider::open_commit_diff_descriptor(),
                    handler,
                )
                .expect("Open Commit Diff registration");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
            graph.update(cx, |graph, cx| {
                graph.dispatch_repo_command(OPEN_COMMIT_DIFF, json!({"hash": "abc123"}), cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(
            captured.borrow_mut().take(),
            Some(json!({"hash": "abc123", "repo": "/repo"}))
        );
    }

    #[gpui::test]
    fn git_cherry_pick_of_an_unknown_hash_is_no_target(cx: &mut TestAppContext) {
        let git = Arc::new(FakeGit::default());
        *git.cherry_pick_result.lock().expect("cherry-pick result") =
            Err("fatal: bad revision 'missing'".to_string());
        let (_graph, _runtime) = setup(cx, git);

        let error =
            run(cx, CHERRY_PICK, json!({"hash": "missing"})).expect_err("unknown commit hash");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }
}
