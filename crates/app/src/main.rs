// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Labonair desktop app entry point: sets up logging, user scripting and the
//! automation hub, then opens the native GPUI window hosting `labonair-shell`.

use std::sync::Arc;

use gpui::{
    point, prelude::*, px, size, App, Application, AsyncApp, Bounds, TitlebarOptions, WindowBounds,
    WindowOptions,
};

use gpui_component::Root;

mod dock_icon;
use labonair_shell::{window_state, AppComposition, AppShell};
use tracing_subscriber::EnvFilter;

/// Keeps the dedicated Lua worker and watched entry point alive for the app.
#[derive(Clone)]
struct UserScriptRuntime {
    worker: Option<labonair_scripting::ScriptWorker>,
    entry: std::path::PathBuf,
    config_dir: std::path::PathBuf,
    initial_error: Option<String>,
}

impl gpui::Global for UserScriptRuntime {}

#[derive(Clone)]
struct AutomationEventHub(labonair_automation_core::EventHub);

impl gpui::Global for AutomationEventHub {}

#[derive(Clone, Default)]
struct ScriptEventPump(Option<std::sync::mpsc::SyncSender<()>>);

impl gpui::Global for ScriptEventPump {}

#[derive(Clone, Copy, Default)]
struct ScriptHostPump;

impl gpui::Global for ScriptHostPump {}

/// `tracing` logging: default-off for noisy deps, `debug` for our crates, all
/// overridable via `RUST_LOG`.
fn init_logging() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,labonair=debug"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(true)
        .with_target(true)
        .init();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let safe_mode = std::env::args().any(|arg| arg == "--safe-mode")
        || std::env::var("LABONAIR_NO_INIT").is_ok_and(|value| value == "1");
    let (script_contribution, script_runtime) = load_user_script(safe_mode);
    let script_settings = script_contribution
        .settings_content()
        .unwrap_or_else(|error| {
            tracing::error!(%error, "labonair init.lua");
            Default::default()
        });
    let script_bindings = script_contribution.bindings.clone();
    let script_setting_lines = script_contribution.setting_lines.clone();

    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("failed to start tokio runtime: {error}"))?;
    let tokio_handle = runtime.handle().clone();
    let guard = runtime.enter();

    let data_dir = labonair_filesystem::paths::data_dir();
    let composition = AppComposition::new(&data_dir)
        .map_err(|error| format!("failed to initialize application state: {error}"))?;
    let automation_events = composition.automation_events().clone();
    composition.spawn_workers();
    #[cfg(debug_assertions)]
    composition.spawn_event_logger();

    // Keep both the runtime and the entered guard alive for the process: GPUI
    // drives its foreground executor (`cx.spawn`) on this same main thread,
    // and code reached from it — e.g. `labonair-git-transport`'s local
    // executor — calls the ambient `tokio::task::spawn_blocking`/
    // `Handle::current()` instead of the explicit `tokio_handle` threaded
    // elsewhere. Dropping the guard here removed the main thread's Tokio
    // context before the app even opened its window, so every local git
    // command run from GPUI's event loop (e.g. the git-gutter refresh on
    // every file open) panicked with "there is no reactor running" and
    // aborted the whole process.
    std::mem::forget(guard);
    std::mem::forget(runtime);

    tracing::info!("Labonair-rust starting");

    let (open_urls_tx, open_urls_rx) = tokio::sync::mpsc::unbounded_channel();
    let application = Application::new().with_assets(labonair_shell::Assets);
    application.on_open_urls(move |urls| {
        let _ = open_urls_tx.send(urls);
    });
    application.run(move |cx: &mut App| {
        cx.set_global(AutomationEventHub(automation_events.clone()));
        register_script_guidance(cx);
        labonair_shell::keymap_loader::init_script_keymap(cx, script_bindings.clone());
        if let Some(runtime) = script_runtime.clone() {
            cx.set_global(runtime.clone());
            if let Some(worker) = runtime.worker.clone() {
                let actions = worker
                    .snapshot()
                    .map(|contribution| contribution.actions)
                    .unwrap_or_default();
                sync_script_commands(cx, worker, actions);
            }
            watch_user_script(cx, runtime);
            let has_events = cx
                .global::<UserScriptRuntime>()
                .worker
                .as_ref()
                .and_then(|worker| worker.snapshot().ok())
                .is_some_and(|contribution| !contribution.events.is_empty());
            sync_script_event_pump(cx, has_events);
        }
        automation_events.publish(
            labonair_automation_core::EventKind::AppStarted,
            labonair_automation_core::EventIdentity::default(),
        );
        let quit_events = automation_events.clone();
        cx.on_app_quit(move |_| {
            quit_events.publish(
                labonair_automation_core::EventKind::AppQuitting,
                labonair_automation_core::EventIdentity::default(),
            );
            async {}
        })
        .detach();
        // Dock / cmd-tab icon for the un-bundled `cargo run` binary
        // (a packaged `.app` uses the embedded `icon.icns` instead).
        dock_icon::set_dock_icon();
        labonair_shell::init_fonts(cx);
        // layered SettingsStore (default < user < …) — before
        // the first render, before gpui-component so nothing built below
        // can race a `XSettings::get(cx)` call against an unpopulated
        // store.
        labonair_shell::init_settings_with_script(
            cx,
            script_settings.clone(),
            script_setting_lines.clone(),
        );
        gpui_component::init(cx);
        let bounds = window_state::load()
            .unwrap_or_else(|| Bounds::centered(None, size(px(1200.0), px(800.0)), cx));
        let Some(window) = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_background: labonair_shell::window_background(cx),
                    titlebar: Some(TitlebarOptions {
                        // Reference uses macOS `titleBarStyle: "Overlay"` +
                        // `hiddenTitle: true`: one transparent overlay titlebar
                        // with the traffic lights floating over the app's own
                        // header. No OS-drawn title text.
                        title: None,
                        appears_transparent: true,
                        // Vertically centre the 14px-tall traffic lights inside
                        // the 40px custom header.
                        traffic_light_position: Some(point(px(19.0), px((40.0 - 14.0) / 2.0))),
                    }),
                    window_min_size: Some(size(px(720.0), px(480.0))),
                    // Moves start from the titlebar background only
                    // (`labonair_shell::window_drag`), never via a tab.
                    is_movable: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let theme = labonair_shell::init_theme(window.appearance(), cx);
                    labonair_shell::apply_window_blur(window, cx);
                    window
                        .observe_window_appearance({
                            let theme = theme.clone();
                            move |window, cx| {
                                let appearance = window.appearance();
                                theme.update(cx, |store, cx| {
                                    store.set_system_appearance(appearance, cx)
                                });
                            }
                        })
                        .detach();
                    let background = labonair_shell::init_background(cx);
                    let notifications = labonair_shell::init_notifications(cx);
                    let script_error = cx.try_global::<UserScriptRuntime>().and_then(|runtime| {
                        runtime
                            .initial_error
                            .as_ref()
                            .map(|message| (runtime.entry.clone(), message.clone()))
                    });
                    if let Some((path, message)) = script_error {
                        labonair_shell::notify_script_error(cx, &path, message);
                    }
                    labonair_shell::init_activity(cx);
                    let composition = composition.clone();
                    let tokio_handle = tokio_handle.clone();
                    // The window's first layer must be a `gpui_component::Root`
                    // so gpui-component primitives (Input, popovers, dialogs,
                    // notifications) can reach their deferred render layers.
                    let shell = cx.new(|cx| {
                        AppShell::new(
                            theme,
                            background,
                            notifications,
                            composition,
                            tokio_handle,
                            window,
                            cx,
                        )
                    });
                    let shell_view: gpui::AnyView = shell.into();
                    cx.new(|cx| Root::new(shell_view, window, cx))
                },
            )
            .inspect_err(|error| tracing::error!(%error, "failed to open window"))
            .ok()
        else {
            cx.quit();
            return;
        };
        if let Some(worker) = cx
            .try_global::<UserScriptRuntime>()
            .and_then(|runtime| runtime.worker.clone())
        {
            sync_script_host_pump(cx, worker);
        }
        labonair_shell::init_menus(cx);
        cx.activate(true);
        if let Err(error) = window.update(cx, |_, window, _| window.activate_window()) {
            tracing::warn!(%error, "failed to activate main window");
        }

        let mut open_urls_rx = open_urls_rx;
        cx.spawn(async move |cx| {
            while let Some(urls) = open_urls_rx.recv().await {
                let handled = cx.update(|cx| {
                    urls.into_iter()
                        .filter(|url| labonair_shell::handle_open_url(url, cx))
                        .count()
                });
                if handled.is_err() {
                    break;
                }
            }
        })
        .detach();
    });
    Ok(())
}

fn load_user_script(
    safe_mode: bool,
) -> (
    labonair_scripting::ScriptContribution,
    Option<UserScriptRuntime>,
) {
    if safe_mode {
        return (Default::default(), None);
    }
    let config_dir = labonair_filesystem::paths::config_dir();
    let entry = std::env::var_os("LABONAIR_INIT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| config_dir.join("init.lua"));
    if !entry.is_file() {
        return (
            Default::default(),
            Some(UserScriptRuntime {
                worker: None,
                entry,
                config_dir,
                initial_error: None,
            }),
        );
    }
    let source = match std::fs::read_to_string(&entry) {
        Ok(source) => source,
        Err(error) => {
            tracing::error!(path = %entry.display(), %error, "labonair init.lua: could not read");
            return (
                Default::default(),
                Some(UserScriptRuntime {
                    worker: None,
                    entry,
                    config_dir,
                    initial_error: Some(format!("could not read init.lua: {error}")),
                }),
            );
        }
    };
    let worker = match labonair_scripting::ScriptWorker::spawn(config_dir.clone()) {
        Ok(worker) => worker,
        Err(error) => {
            tracing::error!(%error, "labonair init.lua");
            return (
                Default::default(),
                Some(UserScriptRuntime {
                    worker: None,
                    entry,
                    config_dir,
                    initial_error: Some(error.to_string()),
                }),
            );
        }
    };
    let result = worker.reload(source).and_then(|result| {
        result
            .recv_timeout(labonair_scripting::LOAD_BUDGET + std::time::Duration::from_secs(1))
            .map_err(|error| labonair_scripting::ScriptError::Evaluation(error.to_string()))?
    });
    match result {
        Ok(contribution) => match contribution.settings_content() {
            Ok(_) => (
                contribution,
                Some(UserScriptRuntime {
                    worker: Some(worker),
                    entry,
                    config_dir,
                    initial_error: None,
                }),
            ),
            Err(error) => {
                tracing::error!(path = %entry.display(), %error, "labonair init.lua");
                (
                    Default::default(),
                    Some(UserScriptRuntime {
                        worker: Some(worker),
                        entry,
                        config_dir,
                        initial_error: Some(error.to_string()),
                    }),
                )
            }
        },
        Err(error) => {
            tracing::error!(path = %entry.display(), %error, "labonair init.lua");
            (
                Default::default(),
                Some(UserScriptRuntime {
                    worker: Some(worker),
                    entry,
                    config_dir,
                    initial_error: Some(error.to_string()),
                }),
            )
        }
    }
}

fn watch_user_script(cx: &mut App, runtime: UserScriptRuntime) {
    labonair_shell::watch_user_script_files(cx, runtime.config_dir, runtime.entry, |cx| {
        reload_user_script(cx)
    });
}

fn sync_script_commands(
    cx: &mut App,
    worker: labonair_scripting::ScriptWorker,
    actions: Vec<labonair_scripting::ScriptAction>,
) {
    use labonair_commands_core::{
        Access, ArgKind, ArgSpec, CommandDescriptor, CommandId, ResultSchema, Scope,
    };

    let mut contributions = Vec::new();
    for action in actions {
        let id = match CommandId::intern(&action.name) {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "invalid script action id; skipping");
                continue;
            }
        };
        let mut descriptor = CommandDescriptor::new(id, action.title, action.category)
            .with_access(Access::Execute)
            .with_scope(Scope::App)
            .with_result(ResultSchema::object([("queued", ResultSchema::boolean())]));
        let keywords = action
            .keywords
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        descriptor.search_terms = keywords.iter().map(|term| (*term).to_owned()).collect();
        descriptor.contexts = action
            .contexts
            .iter()
            .filter_map(|context| script_command_context(context))
            .collect();
        let mut invalid_args = false;
        if let Some(args) = action.args.as_object() {
            for (name, value) in args {
                let Some(spec) = value.as_str() else {
                    tracing::warn!(
                        command = action.name,
                        argument = name,
                        "invalid script action argument; skipping action"
                    );
                    invalid_args = true;
                    break;
                };
                let (kind, optional) = match spec.strip_suffix('?') {
                    Some(kind) => (kind, true),
                    None => (spec, false),
                };
                let kind = match kind {
                    "string" => ArgKind::String,
                    "number" => ArgKind::Number,
                    "integer" => ArgKind::Integer,
                    "boolean" => ArgKind::Boolean,
                    "object" => ArgKind::Object,
                    "array" => ArgKind::Array,
                    "any" => ArgKind::Any,
                    _ => {
                        tracing::warn!(
                            command = action.name,
                            argument = name,
                            "unknown script action argument type; skipping action"
                        );
                        invalid_args = true;
                        break;
                    }
                };
                descriptor = descriptor.with_arg(if optional {
                    ArgSpec::optional(name, kind, "")
                } else {
                    ArgSpec::required(name, kind, "")
                });
            }
        }
        if invalid_args {
            continue;
        }
        let callback_id = action.callback_id;
        let action_name = action.name;
        let worker = worker.clone();
        let handler: labonair_commands::Handler = std::rc::Rc::new(move |call, _cx| {
            match worker.invoke(callback_id.clone(), call.args) {
                Ok(callback) => {
                    drop(callback);
                    gpui::Task::ready(Ok(serde_json::json!({"queued": true})))
                }
                Err(error) => gpui::Task::ready(Err(
                    labonair_commands_core::CommandError::unavailable(error.to_string()),
                )),
            }
        });
        tracing::debug!(command = action_name, "staging user script command");
        contributions.push((descriptor, handler));
    }
    let mut commands = cx
        .try_global::<labonair_commands::Commands>()
        .cloned()
        .unwrap_or_default();
    if let Err(error) = commands.replace_runtime("user-script", contributions) {
        tracing::warn!(%error, "user script commands were not replaced");
        return;
    }
    cx.set_global(commands);
}

fn register_script_guidance(cx: &mut App) {
    let descriptor = labonair_scripting::command_provider::open_init_lua_descriptor();
    let init_file = labonair_filesystem::paths::config_dir().join("init.lua");
    let handler: labonair_commands::Handler = std::rc::Rc::new(move |_call, cx| {
        cx.reveal_path(&init_file);
        gpui::Task::ready(Ok(serde_json::json!({"opened": true})))
    });
    let mut commands = cx
        .try_global::<labonair_commands::Commands>()
        .cloned()
        .unwrap_or_default();
    if let Err(error) = commands.register_runtime("scripting-guidance", descriptor, handler) {
        tracing::warn!(%error, "could not register script guidance command");
    }
    cx.set_global(commands);
}

fn script_command_context(context: &str) -> Option<labonair_commands_core::CommandContext> {
    use labonair_commands_core::CommandContext;
    Some(match context {
        "Terminal" => CommandContext::Terminal,
        "Editor" => CommandContext::Editor,
        "EditorVim" => CommandContext::EditorVim,
        "EditorHelix" => CommandContext::EditorHelix,
        "EditorSnippetNext" => CommandContext::EditorSnippetNext,
        "EditorSnippetPrevious" => CommandContext::EditorSnippetPrevious,
        "CallHierarchyPicker" => CommandContext::CallHierarchyPicker,
        "Preview" => CommandContext::Preview,
        "Diff" => CommandContext::Diff,
        "Sftp" => CommandContext::Sftp,
        "Home" => CommandContext::Home,
        "SshTerminal" => CommandContext::SshTerminal,
        "Pane" => CommandContext::Pane,
        _ => return None,
    })
}

fn sync_script_event_pump(cx: &mut App, enabled: bool) {
    let active = cx
        .try_global::<ScriptEventPump>()
        .and_then(|pump| pump.0.as_ref())
        .is_some();
    if enabled == active {
        return;
    }
    if !enabled {
        if let Some(sender) = cx
            .try_global::<ScriptEventPump>()
            .and_then(|pump| pump.0.as_ref())
        {
            let _ = sender.try_send(());
        }
        cx.set_global(ScriptEventPump::default());
        return;
    }
    let Some(worker) = cx
        .try_global::<UserScriptRuntime>()
        .and_then(|runtime| runtime.worker.clone())
    else {
        return;
    };
    let Some(hub) = cx
        .try_global::<AutomationEventHub>()
        .map(|hub| hub.0.clone())
    else {
        return;
    };
    let Some(events) = hub.subscribe(None::<Vec<String>>, 256) else {
        tracing::warn!("could not subscribe script worker to automation events");
        return;
    };
    let (stop_sender, stop_receiver) = std::sync::mpsc::sync_channel(1);
    let task = std::thread::Builder::new()
        .name("labonair-script-events".into())
        .spawn(move || loop {
            if stop_receiver.try_recv().is_ok() {
                break;
            }
            match events.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(event) => {
                    let name = event.event_type.clone();
                    match serde_json::to_value(event) {
                        Ok(value) => match worker.publish_event(name, value) {
                            Ok(()) => {}
                            Err(labonair_scripting::ScriptError::QueueFull) => {
                                tracing::debug!("script event queue is full; event skipped");
                            }
                            Err(labonair_scripting::ScriptError::WorkerUnavailable) => break,
                            Err(_) => tracing::debug!("script event could not be queued"),
                        },
                        Err(error) => {
                            tracing::warn!(%error, "could not encode automation event for Lua")
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        });
    match task {
        Ok(_) => {
            let shutdown = stop_sender.clone();
            let _ = cx.on_app_quit(move |_| {
                let shutdown = shutdown.clone();
                async move {
                    let _ = shutdown.try_send(());
                }
            });
            cx.set_global(ScriptEventPump(Some(stop_sender)));
        }
        Err(error) => tracing::warn!(%error, "could not start script event delivery"),
    }
}

fn sync_script_host_pump(cx: &mut App, worker: labonair_scripting::ScriptWorker) {
    if cx.try_global::<ScriptHostPump>().is_some() {
        return;
    }
    let Some(client) = labonair_shell::script_command_client(cx) else {
        tracing::warn!("script host bridge is unavailable before shell command setup");
        return;
    };
    cx.set_global(ScriptHostPump);
    cx.spawn(async move |cx| loop {
        match worker.try_recv_host_request() {
            Ok(Some(request)) => {
                if !request.try_begin() {
                    continue;
                }
                if request.origin != "lua" {
                    request.respond(Err("script host request has an invalid origin".into()));
                    continue;
                }
                let method = request.method.clone();
                match method.as_str() {
                    "workspace.list" => {
                        match labonair_scripting::host_calls::script_workspace_list_kind(&request.params) {
                            Ok(kind @ ("pane" | "tab" | "space")) => {
                                start_script_host_command(
                                    cx,
                                    client,
                                    request,
                                    ScriptHostCommand::List(kind),
                                );
                            }
                            Ok(_) => unreachable!("workspace list parser limits kinds"),
                            Err(error) => request.respond(Err(error)),
                        }
                    }
                    "command.invoke" => match labonair_scripting::host_calls::script_command_args(&request.params) {
                        Ok((command, args, target)) => {
                            start_script_host_command(
                                cx,
                                client,
                                request,
                                ScriptHostCommand::Invoke {
                                    command,
                                    args,
                                    target,
                                },
                            );
                        }
                        Err(error) => request.respond(Err(error)),
                    },
                    "process.exec" => match labonair_scripting::host_calls::script_exec_args(&request.params) {
                        Ok((argv, cwd, timeout)) => {
                            let spawn_result = std::thread::Builder::new()
                                .name("labonair-script-process".into())
                                .spawn(move || {
                                    let result = labonair_scripting::host_calls::run_script_process(
                                        &request,
                                        &argv,
                                        cwd.as_deref(),
                                        timeout,
                                    );
                                    request.respond(result);
                                });
                            if let Err(error) = spawn_result {
                                // The request is moved into the closure only if spawning succeeds.
                                tracing::warn!(%error, "could not start user script process worker");
                            }
                        }
                        Err(error) => request.respond(Err(error)),
                    },
                    method => request.respond(Err(format!(
                        "unsupported script host method `{method}`"
                    ))),
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "script host request queue is unavailable");
                break;
            }
        }
        match worker.try_recv_callback_failure() {
            Ok(Some(failure)) => {
                let _ = cx.update(|app| {
                    if let Some(path) = app
                        .try_global::<UserScriptRuntime>()
                        .map(|runtime| runtime.entry.clone())
                    {
                        labonair_shell::notify_script_error(
                            app,
                            &path,
                            format!(
                                "Callback {} was disabled after repeated failures: {}",
                                failure.callback_id, failure.message
                            ),
                        );
                    }
                });
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "script callback failure queue is unavailable"),
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    })
    .detach();
}

enum ScriptHostCommand {
    List(&'static str),
    Invoke {
        command: String,
        args: serde_json::Value,
        target: labonair_commands_core::CommandTarget,
    },
}

fn start_script_host_command(
    cx: &mut AsyncApp,
    client: labonair_shell::ScriptCommandClient,
    request: labonair_scripting::ScriptHostRequest,
    command: ScriptHostCommand,
) {
    let cancel = Arc::clone(&request.cancel);
    cx.spawn(async move |cx| {
        let result = match command {
            ScriptHostCommand::List(kind) => client.list(cx, kind, cancel).await,
            ScriptHostCommand::Invoke {
                command,
                args,
                target,
            } => client.invoke(cx, command, args, target, cancel).await,
        }
        .map_err(|error| error.message);
        request.respond(result);
    })
    .detach();
}

fn reload_user_script(cx: &mut App) {
    let Some(runtime) = cx.try_global::<UserScriptRuntime>().cloned() else {
        return;
    };
    cx.spawn(async move |cx| {
        let worker = runtime.worker.clone();
        let config_dir = runtime.config_dir.clone();
        let entry = runtime.entry.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let source = match std::fs::read_to_string(&entry) {
                    Ok(source) => source,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => return Err(error.to_string()),
                };
                let worker = match worker {
                    Some(worker) => worker,
                    None => labonair_scripting::ScriptWorker::spawn(config_dir)
                        .map_err(|error| error.to_string())?,
                };
                let response = worker.reload(source).map_err(|error| error.to_string())?;
                let contribution = response
                    .recv_timeout(
                        labonair_scripting::LOAD_BUDGET + std::time::Duration::from_secs(1),
                    )
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((worker, contribution))
            })
            .await;
        match result {
            Ok((worker, contribution)) => match contribution.settings_content() {
                Ok(settings) => {
                    let bindings = contribution.bindings;
                    let setting_lines = contribution.setting_lines;
                    let has_events = !contribution.events.is_empty();
                    let actions = contribution.actions;
                    let _ = cx.update(|cx| {
                        let command_worker = worker.clone();
                        cx.update_global::<UserScriptRuntime, _>(|runtime, _| {
                            runtime.worker = Some(worker);
                            runtime.initial_error = None;
                        });
                        labonair_shell::apply_script_settings(cx, settings, setting_lines);
                        labonair_shell::keymap_loader::update_script_keymap(cx, bindings);
                        sync_script_host_pump(cx, command_worker.clone());
                        sync_script_commands(cx, command_worker, actions);
                        sync_script_event_pump(cx, has_events);
                    });
                }
                Err(error) => {
                    let path = runtime.entry.clone();
                    let message = error.to_string();
                    let _ = cx.update(|cx| {
                        labonair_shell::notify_script_error(cx, &path, message);
                    });
                }
            },
            Err(error) => {
                let path = runtime.entry.clone();
                let _ = cx.update(|cx| {
                    labonair_shell::notify_script_error(cx, &path, error);
                });
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        rc::Rc,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc::Receiver,
            Arc,
        },
        thread,
        time::{Duration, Instant},
    };

    use gpui::{App, Task, TestAppContext};
    use labonair_commands::{CommandServices, Commands, Handler, HostAccessSource};
    use labonair_commands_core::{
        Access, CommandDescriptor, CommandError, CommandId, CommandTarget, HostAccess, Scope,
    };
    use serde_json::{json, Value};

    use super::load_user_script;
    use super::{start_script_host_command, sync_script_commands, ScriptHostCommand};
    use labonair_scripting::{ScriptHostRequest, ScriptWorker};
    use labonair_shell::ScriptCommandClient;

    static NEXT_CONFIG: AtomicU64 = AtomicU64::new(0);

    struct UnrestrictedHostAccess;

    impl HostAccessSource for UnrestrictedHostAccess {
        fn snapshot(&self, _cx: &App) -> Task<Result<HostAccess, String>> {
            Task::ready(Ok(HostAccess::unrestricted()))
        }
    }

    struct DropSignal(Arc<AtomicBool>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    struct ScriptInvocation {
        config_dir: PathBuf,
        worker: ScriptWorker,
        callback: Option<Receiver<Result<Value, labonair_scripting::ScriptError>>>,
        request: ScriptHostRequest,
    }

    fn script_worker_for_command(command: &str, event_callback: bool) -> ScriptInvocation {
        let root = std::env::temp_dir().join(format!(
            "labonair-app-script-host-{}-{}",
            std::process::id(),
            NEXT_CONFIG.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create script config directory");
        let worker = ScriptWorker::spawn(root.clone()).expect("start script worker");
        let source = if event_callback {
            format!(
                "lab.on('terminal.bell', function() local value, err = lab.invoke('{command}', {{}}); return {{value=value,error=err}} end)"
            )
        } else {
            format!(
                "lab.action{{name='user::Call', run=function() local value, err = lab.invoke('{command}', {{}}); return {{value=value,error=err}} end}}"
            )
        };
        let contribution = worker
            .reload(source)
            .expect("queue script load")
            .recv_timeout(Duration::from_secs(5))
            .expect("script load response")
            .expect("script loads");
        let callback = if event_callback {
            worker
                .publish_event("terminal.bell", Value::Null)
                .expect("publish event");
            None
        } else {
            Some(
                worker
                    .invoke(contribution.actions[0].callback_id.clone(), Value::Null)
                    .expect("queue script action"),
            )
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        let request = loop {
            if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
                break request;
            }
            assert!(Instant::now() < deadline, "script command request");
            thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(request.method, "command.invoke");
        assert!(request.try_begin());
        ScriptInvocation {
            config_dir: root,
            worker,
            callback,
            request,
        }
    }

    fn install_host_access(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(CommandServices {
                host_access: Some(Rc::new(UnrestrictedHostAccess)),
                ..Default::default()
            });
        });
    }

    fn register_command(commands: &mut Commands, name: &str, handler: Handler) {
        let id = CommandId::intern(name).expect("command id");
        commands
            .register(
                CommandDescriptor::new(id, name, "Test")
                    .with_access(Access::Change)
                    .with_scope(Scope::App),
                handler,
            )
            .expect("register test command");
    }

    fn start_host_command(cx: &mut TestAppContext, request: ScriptHostRequest, command: &str) {
        let command = command.to_owned();
        cx.update(|cx| {
            cx.spawn(async move |cx| {
                start_script_host_command(
                    cx,
                    ScriptCommandClient,
                    request,
                    ScriptHostCommand::Invoke {
                        command,
                        args: Value::Null,
                        target: CommandTarget::default(),
                    },
                );
            })
            .detach();
        });
    }

    #[gpui::test]
    fn script_actions_are_invokable_through_the_owner_dispatcher(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!(
            "labonair-app-script-action-{}-{}",
            std::process::id(),
            NEXT_CONFIG.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create script config directory");
        let worker = ScriptWorker::spawn(root.clone()).expect("start script worker");
        let contribution = worker
            .reload(
                "lab.action{name='user::Queued', title='Queued', category='Test', run=function() return true end}"
                    .to_owned(),
            )
            .expect("queue script load")
            .recv_timeout(Duration::from_secs(5))
            .expect("script load response")
            .expect("script loads");
        cx.update(|cx| sync_script_commands(cx, worker.clone(), contribution.actions));
        install_host_access(cx);

        let result = Rc::new(std::cell::RefCell::new(None));
        let slot = result.clone();
        cx.update(|cx| {
            cx.spawn(async move |cx| {
                let task = ScriptCommandClient.invoke(
                    cx,
                    "user::Queued".into(),
                    Value::Null,
                    CommandTarget::default(),
                    Arc::new(AtomicBool::new(false)),
                );
                *slot.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        assert_eq!(
            result
                .borrow_mut()
                .take()
                .expect("command answered")
                .unwrap(),
            json!({"queued": true})
        );
        cx.update(|cx| {
            let mut commands = cx.global::<Commands>().clone();
            commands.remove_source("user-script");
            cx.set_global(commands);
        });
        drop(worker);
        fs::remove_dir_all(root).expect("remove script config directory");
    }

    #[test]
    fn safe_mode_skips_script_runtime_and_contributions() {
        let (contribution, runtime) = load_user_script(true);
        assert!(contribution.settings.is_empty());
        assert!(contribution.bindings.is_empty());
        assert!(runtime.is_none());
    }

    #[gpui::test]
    fn two_lab_invoke_calls_run_concurrently(cx: &mut TestAppContext) {
        let slow = script_worker_for_command("user::Slow", false);
        let fast = script_worker_for_command("user::Fast", false);
        let slow_callback = slow.callback.expect("action callback");
        let fast_callback = fast.callback.expect("action callback");

        let slow_started = Arc::new(AtomicBool::new(false));
        let slow_started_handler = Arc::clone(&slow_started);
        let (release_slow, wait_for_slow) = tokio::sync::oneshot::channel::<()>();
        let wait_for_slow = std::cell::RefCell::new(Some(wait_for_slow));
        let mut commands = Commands::default();
        register_command(
            &mut commands,
            "user::Slow",
            Rc::new(move |_, cx| {
                slow_started_handler.store(true, Ordering::Release);
                let wait = wait_for_slow
                    .borrow_mut()
                    .take()
                    .expect("slow command runs once");
                cx.spawn(async move |_| {
                    wait.await.map_err(|_| CommandError::cancelled())?;
                    Ok(json!({"kind": "slow"}))
                })
            }),
        );
        register_command(
            &mut commands,
            "user::Fast",
            Rc::new(|_, _| Task::ready(Ok(json!({"kind": "fast"})))),
        );
        cx.update(|cx| cx.set_global(commands));
        install_host_access(cx);

        start_host_command(cx, slow.request, "user::Slow");
        start_host_command(cx, fast.request, "user::Fast");
        cx.run_until_parked();

        assert!(slow_started.load(Ordering::Acquire));
        assert_eq!(
            fast_callback
                .recv_timeout(Duration::from_secs(1))
                .expect("fast callback answers while slow command is pending")
                .expect("fast callback succeeds"),
            json!({"value": {"kind": "fast"}})
        );
        assert!(matches!(
            slow_callback.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));

        release_slow.send(()).expect("release slow command");
        cx.run_until_parked();
        assert_eq!(
            slow_callback
                .recv_timeout(Duration::from_secs(1))
                .expect("slow callback answers after its command finishes")
                .expect("slow callback succeeds"),
            json!({"value": {"kind": "slow"}})
        );

        drop((slow.worker, fast.worker));
        fs::remove_dir_all(slow.config_dir).expect("remove slow config directory");
        fs::remove_dir_all(fast.config_dir).expect("remove fast config directory");
    }

    #[gpui::test]
    fn a_budget_expiry_drops_the_pending_command_task(cx: &mut TestAppContext) {
        let invocation = script_worker_for_command("user::Pending", true);
        assert!(invocation.callback.is_none());
        let cancel = Arc::clone(&invocation.request.cancel);
        let result_waiter_dropped = Arc::new(AtomicBool::new(false));
        let result_waiter_dropped_handler = Arc::clone(&result_waiter_dropped);
        let result_waiter_started = Arc::new(AtomicBool::new(false));
        let result_waiter_started_handler = Arc::clone(&result_waiter_started);
        let owner_work_started = Arc::new(AtomicBool::new(false));
        let owner_work_started_handler = Arc::clone(&owner_work_started);
        let owner_work_completed = Arc::new(AtomicBool::new(false));
        let owner_work_completed_handler = Arc::clone(&owner_work_completed);
        let (release_owner_work, wait_for_owner_work) = tokio::sync::oneshot::channel::<()>();
        let wait_for_owner_work = std::cell::RefCell::new(Some(wait_for_owner_work));
        let release_owner_work = std::cell::RefCell::new(Some(release_owner_work));
        let mut commands = Commands::default();
        register_command(
            &mut commands,
            "user::Pending",
            Rc::new(move |_, cx| {
                let wait = wait_for_owner_work
                    .borrow_mut()
                    .take()
                    .expect("pending command runs once");
                let (complete, result) =
                    tokio::sync::oneshot::channel::<Result<Value, CommandError>>();
                let owner_work_started = Arc::clone(&owner_work_started_handler);
                let owner_work_completed = Arc::clone(&owner_work_completed_handler);
                cx.spawn(async move |_| {
                    owner_work_started.store(true, Ordering::Release);
                    let _ = wait.await;
                    owner_work_completed.store(true, Ordering::Release);
                    let _ = complete.send(Ok(Value::Null));
                })
                .detach();
                let result_waiter_dropped = Arc::clone(&result_waiter_dropped_handler);
                let result_waiter_started = Arc::clone(&result_waiter_started_handler);
                let signal = DropSignal(result_waiter_dropped);
                cx.spawn(async move |_| {
                    let _signal = signal;
                    result_waiter_started.store(true, Ordering::Release);
                    result
                        .await
                        .unwrap_or_else(|_| Err(CommandError::cancelled()))
                })
            }),
        );
        cx.update(|cx| cx.set_global(commands));
        install_host_access(cx);
        start_host_command(cx, invocation.request, "user::Pending");
        cx.run_until_parked();

        let waiter_deadline = Instant::now() + Duration::from_secs(2);
        while !result_waiter_started.load(Ordering::Acquire) {
            assert!(Instant::now() < waiter_deadline, "result waiter starts");
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
            thread::sleep(Duration::from_millis(5));
        }

        let deadline = Instant::now() + Duration::from_secs(7);
        while !cancel.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "event callback budget expires");
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
            thread::sleep(Duration::from_millis(10));
        }
        let drop_deadline = Instant::now() + Duration::from_secs(2);
        while !result_waiter_dropped.load(Ordering::Acquire) {
            assert!(
                Instant::now() < drop_deadline,
                "command result waiter is dropped"
            );
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(owner_work_started.load(Ordering::Acquire));
        assert!(result_waiter_dropped.load(Ordering::Acquire));
        assert!(!owner_work_completed.load(Ordering::Acquire));
        release_owner_work
            .borrow_mut()
            .take()
            .expect("owner work release")
            .send(())
            .expect("release owner work");
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        assert!(owner_work_completed.load(Ordering::Acquire));

        drop(invocation.worker);
        fs::remove_dir_all(invocation.config_dir).expect("remove config directory");
    }
}
