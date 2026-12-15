// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet command execution and completion.

use super::*;

pub(super) struct CommandRunRequest {
    pub(super) snippet: CommandSnippet,
    pub(super) mode: ExecMode,
    pub(super) supplied_vars: HashMap<String, String>,
    pub(super) actor: Actor,
    pub(super) target_pane: Option<String>,
    pub(super) completion: Option<tokio::sync::oneshot::Sender<labonair_commands::CommandResult>>,
}

impl SnippetsView {
    pub(super) fn start_command_run(
        &mut self,
        request: CommandRunRequest,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<labonair_commands::CommandResult> {
        let CommandRunRequest {
            snippet,
            mode,
            supplied_vars,
            actor,
            target_pane,
            completion,
        } = request;
        let vars = extract_snippet_variables(&snippet.command);
        if supplied_vars
            .keys()
            .any(|name| !vars.iter().any(|var| var.name == *name))
        {
            return complete_run(
                completion,
                Err(CommandError::bad_args(
                    "`vars` contains a name that the snippet does not use",
                )),
            );
        }
        let mut resolved_vars: HashMap<String, String> = vars
            .iter()
            .filter_map(|var| {
                var.default_value
                    .as_ref()
                    .map(|value| (var.name.clone(), value.clone()))
            })
            .collect();
        resolved_vars.extend(supplied_vars);
        let missing = vars
            .iter()
            .any(|var| !resolved_vars.contains_key(&var.name));
        if missing && actor == Actor::Automation {
            return complete_run(
                completion,
                Err(CommandError::bad_args(
                    "`vars` must provide a value for every snippet variable without a default",
                )),
            );
        }
        if missing && window.is_none() {
            return complete_run(
                completion,
                Err(CommandError::unavailable(
                    "snippet variables require an interactive window",
                )),
            );
        }
        if missing {
            let values = vars
                .iter()
                .map(|var| {
                    (
                        var.name.clone(),
                        resolved_vars.get(&var.name).cloned().unwrap_or_default(),
                    )
                })
                .collect();
            self.var_prompt = Some(VarPrompt {
                pending: PendingRun {
                    snippet,
                    mode,
                    target_pane,
                    completion,
                },
                vars,
                values,
                active: 0,
            });
            self.active_field = Some(Field::VarValue);
            cx.notify();
            return None;
        }
        let command = substitute_snippet_variables(&snippet.command, &resolved_vars);
        let pending = PendingRun {
            snippet,
            mode,
            target_pane,
            completion,
        };
        self.dispatch(pending, command, window, cx)
    }

    pub(super) fn submit_var_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.var_prompt.take() else {
            return;
        };
        self.active_field = None;
        let map: HashMap<String, String> = prompt.values.into_iter().collect();
        let command = substitute_snippet_variables(&prompt.pending.snippet.command, &map);
        self.dispatch(prompt.pending, command, Some(window), cx);
    }

    pub(super) fn dispatch(
        &mut self,
        pending: PendingRun,
        command: String,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<labonair_commands::CommandResult> {
        let PendingRun {
            snippet,
            mode,
            target_pane,
            completion,
        } = pending;

        if mode == ExecMode::Inject {
            let Some(pane_id) = target_pane else {
                return complete_run(
                    completion,
                    Err(CommandError::no_target("no terminal pane was resolved")),
                );
            };
            if let Err(error) = self.exec_host.inject_into_terminal(&pane_id, &command, cx) {
                return complete_run(completion, Err(CommandError::unavailable(error)));
            }
            cx.notify();
            return complete_run(completion, Ok(serde_json::Value::Null));
        }

        let host_id = if snippet.target == "ssh" {
            match snippet.host_id.as_deref() {
                Some(id) => Some(id.to_string()),
                None => {
                    let Some(_) = window else {
                        return complete_run(
                            completion,
                            Err(CommandError::unavailable(
                                "selecting a snippet host requires an interactive window",
                            )),
                        );
                    };
                    self.host_picker = Some(HostPicker {
                        pending: PendingRun {
                            snippet,
                            mode,
                            target_pane,
                            completion,
                        },
                        command,
                        selected: String::new(),
                    });
                    self.active_field = Some(Field::Host);
                    cx.notify();
                    return None;
                }
            }
        } else {
            None
        };

        let result = match mode {
            ExecMode::Inject => unreachable!(),
            ExecMode::Terminal => {
                let Some(window) = window else {
                    return complete_run(
                        completion,
                        Err(CommandError::unavailable(
                            "terminal snippet execution requires an interactive window",
                        )),
                    );
                };
                let run = if let Some(host_id) = host_id {
                    self.exec_host
                        .run_snippet_ssh_terminal(host_id, command, window, cx)
                } else {
                    let cwd = snippet.working_dir.clone().filter(|dir| !dir.is_empty());
                    self.exec_host.run_snippet_local(cwd, command, window, cx)
                };
                run.map(|run| serde_json::json!({"run": run}))
                    .ok_or_else(|| {
                        CommandError::unavailable("the terminal could not start the snippet")
                    })
            }
            ExecMode::Silent => self
                .run_silent(&snippet, host_id, command, cx)
                .map(|run| serde_json::json!({"run": run})),
        };
        cx.notify();
        complete_run(completion, result)
    }

    fn run_silent(
        &mut self,
        snippet: &CommandSnippet,
        host_id: Option<String>,
        command: String,
        cx: &mut Context<Self>,
    ) -> Result<String, CommandError> {
        let run_id = new_run_id();
        push_run_log(
            &mut self.run_logs,
            SnippetRunLog {
                run_id: run_id.clone(),
                snippet_name: snippet.name.clone(),
                started_at: now_millis(),
                status: RunStatus::Running,
                exit_code: None,
                lines: Vec::new(),
            },
        );
        self.log_open = true;
        self.selected_run = Some(run_id.clone());

        if let Some(host_id) = host_id {
            let Some(session_id) = self.exec_host.ssh_session_for_host(&host_id, cx) else {
                self.fail_silent(
                    &run_id,
                    "No active SSH session for this host. Open a terminal tab first or use Terminal mode.",
                );
                cx.notify();
                return Err(CommandError::unavailable(
                    "no active SSH session exists for the snippet host",
                ));
            };
            let ssh_executor = self.ssh_executor.clone();
            let events = self.run_event_tx.clone();
            let spawned_run_id = run_id.clone();
            self.tokio.spawn(async move {
                let sink: SnippetRunEventSink = std::sync::Arc::new(move |event| {
                    let event = match event {
                        SnippetRunEvent::Output {
                            run_id,
                            data,
                            stream,
                        } => RunEvent::Output {
                            run_id,
                            data,
                            is_err: stream == OutputStream::Stderr,
                        },
                        SnippetRunEvent::Done {
                            run_id,
                            exit_code,
                            cancelled,
                        } => RunEvent::Done {
                            run_id,
                            exit_code,
                            cancelled,
                        },
                    };
                    let _ = events.send(event);
                });
                let _ = ssh_executor
                    .execute(spawned_run_id, session_id, command, sink)
                    .await;
            });
        } else {
            let working_dir = snippet.working_dir.clone().filter(|s| !s.is_empty());
            let local_runs = self.local_runs.clone();
            let events = self.run_event_tx.clone();
            let spawned_run_id = run_id.clone();
            self.tokio.spawn(async move {
                let sink: SnippetRunEventSink = std::sync::Arc::new(move |event| {
                    let event = match event {
                        SnippetRunEvent::Output {
                            run_id,
                            data,
                            stream,
                        } => RunEvent::Output {
                            run_id,
                            data,
                            is_err: stream == OutputStream::Stderr,
                        },
                        SnippetRunEvent::Done {
                            run_id,
                            exit_code,
                            cancelled,
                        } => RunEvent::Done {
                            run_id,
                            exit_code,
                            cancelled,
                        },
                    };
                    let _ = events.send(event);
                });
                let _ = run_local(spawned_run_id, command, working_dir, &local_runs, sink).await;
            });
        }
        cx.notify();
        Ok(run_id)
    }

    fn fail_silent(&mut self, run_id: &str, message: &str) {
        if let Some(log) = self.run_logs.iter_mut().find(|log| log.run_id == run_id) {
            log.status = RunStatus::Error;
            log.lines.push(RunLine {
                data: format!("{message}\n"),
                is_err: true,
            });
        }
    }
}
