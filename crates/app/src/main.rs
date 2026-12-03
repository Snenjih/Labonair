// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::{
    point, prelude::*, px, size, App, Application, Bounds, TitlebarOptions, WindowBounds,
    WindowOptions,
};

use gpui_component::Root;
use std::io::Read;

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match labonair_cli::dispatch(args) {
        Ok(labonair_cli::Dispatch::RunCli(args)) => std::process::exit(labonair_cli::run(&args)),
        Ok(labonair_cli::Dispatch::StartApp) => {}
        Err(error) => {
            eprintln!("labonair: {error}\nRun `labonair help` for usage.");
            std::process::exit(2);
        }
    }
    let safe_mode = std::env::args().any(|arg| arg == "--safe-mode")
        || std::env::var("LABONAIR_NO_INIT").is_ok_and(|value| value == "1");
    let (script_contribution, script_runtime) = load_user_script(safe_mode);
    let script_settings = script_contribution
        .settings_content()
        .unwrap_or_else(|error| {
            eprintln!("labonair init.lua: {error}");
            Default::default()
        });
    let script_bindings = script_contribution.bindings.clone();
    let script_setting_lines = script_contribution.setting_lines.clone();
    init_logging();

    let runtime = tokio::runtime::Runtime::new().expect("failed to start tokio runtime");
    let tokio_handle = runtime.handle().clone();
    let guard = runtime.enter();

    // ADR 0022: fold the legacy `labonair` data dir into `Labonair` before
    // anything resolves `data_dir()`.
    match labonair_filesystem::paths::migrate_legacy_data_dir() {
        Ok(outcome) => tracing::info!("data dir migration: {outcome:?}"),
        Err(e) => tracing::warn!("data dir migration failed: {e}"),
    }
    let data_dir = labonair_filesystem::paths::data_dir();
    let composition =
        AppComposition::new(&data_dir).expect("failed to initialize application state");
    let automation_events = composition.automation_events().clone();
    composition.spawn_workers();
    #[cfg(debug_assertions)]
    composition.spawn_event_logger();

    // T19-009: one-time migration of the legacy `preferences`/`editor`/`mcp`
    // split into the flat `SettingsContent` area layout (+ `keymap.json` for
    // keybind overrides). Hosts remain owned by their SQLite registry; no
    // host definitions are projected into Settings.
    labonair_shell::migrate_legacy_settings();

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
        // T19-002: layered SettingsStore (default < user < …) — before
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
        let window = cx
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
            .expect("failed to open window");
        if let Some(worker) = cx
            .try_global::<UserScriptRuntime>()
            .and_then(|runtime| runtime.worker.clone())
        {
            sync_script_host_pump(cx, worker);
        }
        labonair_shell::init_menus(cx);
        cx.activate(true);
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("failed to activate main window");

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
            eprintln!(
                "labonair init.lua: could not read {}: {error}",
                entry.display()
            );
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
            eprintln!("labonair init.lua: {error}");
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
                eprintln!("labonair init.lua ({}): {error}", entry.display());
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
            eprintln!("labonair init.lua ({}): {error}", entry.display());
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
    use labonair_command_palette_core::{ArgKind, ArgSpec, CommandDescriptor, CommandId};

    let mut contributions = Vec::new();
    for action in actions {
        let id = match CommandId::intern(&action.name) {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(%error, "invalid script action id; skipping");
                continue;
            }
        };
        let mut descriptor = CommandDescriptor::new(id, action.title, action.category);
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
        let handler: labonair_command_palette_runtime::TypedCommandHandler =
            std::rc::Rc::new(move |args, _invocation, _window, _cx| {
                let callback = worker.invoke(callback_id.clone(), args).map_err(|error| {
                    labonair_command_palette_core::CommandError::unavailable(error.to_string())
                })?;
                drop(callback);
                Ok(serde_json::json!({"queued": true}))
            });
        tracing::debug!(command = action_name, "staging user script command");
        contributions.push((descriptor, handler));
    }
    if let Err(error) =
        labonair_command_palette_runtime::replace_runtime_commands(cx, "user-script", contributions)
    {
        tracing::warn!(%error, "user script commands were not replaced");
    }
}

fn register_script_guidance(cx: &mut App) {
    let id = match labonair_command_palette_core::CommandId::intern("scripting::OpenInitLua") {
        Ok(id) => id,
        Err(error) => {
            tracing::warn!(%error, "could not register script guidance command");
            return;
        }
    };
    let descriptor =
        labonair_command_palette_core::CommandDescriptor::new(id, "Open init.lua", "Scripting")
            .with_search_terms(&["user script", "safe mode", "configuration"]);
    let init_file = labonair_filesystem::paths::config_dir().join("init.lua");
    if let Err(error) = labonair_command_palette_runtime::register_runtime_command(
        cx,
        "scripting-guidance",
        descriptor,
        move |_args, _invocation, _window, cx| {
            cx.reveal_path(&init_file);
            Ok(serde_json::json!({"opened": true}))
        },
    ) {
        tracing::warn!(%error, "could not register script guidance command");
    }
}

fn script_command_context(context: &str) -> Option<labonair_command_palette_core::CommandContext> {
    use labonair_command_palette_core::CommandContext;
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
                        match script_workspace_list_kind(&request.params) {
                            Ok("pane") => request.respond(
                                client.list("pane.list").await.map_err(|error| error.message),
                            ),
                            Ok("tab") => request.respond(
                                client.list("tab.list").await.map_err(|error| error.message),
                            ),
                            Ok("space") => request.respond(
                                client.list("space.list").await.map_err(|error| error.message),
                            ),
                            Ok(_) => unreachable!("workspace list parser limits kinds"),
                            Err(error) => request.respond(Err(error)),
                        }
                    }
                    "command.invoke" => match script_command_args(&request.params) {
                        Ok((command, args, target)) => {
                        // Only this worker task awaits the owner-routed call.
                        // The GPUI foreground never waits for Lua.
                        let result = client
                            .invoke(command, args, target)
                            .await
                            .map_err(|error| error.message);
                        request.respond(result);
                        }
                        Err(error) => request.respond(Err(error)),
                    },
                    "process.exec" => match script_exec_args(&request.params) {
                        Ok((argv, cwd, timeout)) => {
                            let spawn_result = std::thread::Builder::new()
                                .name("labonair-script-process".into())
                                .spawn(move || {
                                    let result = run_script_process(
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

fn script_workspace_list_kind(params: &serde_json::Value) -> Result<&'static str, String> {
    let object = params
        .as_object()
        .ok_or_else(|| "workspace list request must be an object".to_owned())?;
    if object.len() != 1 || !object.contains_key("kind") {
        return Err("workspace list request accepts only kind".into());
    }
    match object.get("kind").and_then(serde_json::Value::as_str) {
        Some("pane") => Ok("pane"),
        Some("tab") => Ok("tab"),
        Some("space") => Ok("space"),
        _ => Err("workspace list kind must be pane, tab, or space".into()),
    }
}

fn script_exec_args(
    params: &serde_json::Value,
) -> Result<(Vec<String>, Option<std::path::PathBuf>, std::time::Duration), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "script process request must be an object".to_owned())?;
    if object
        .keys()
        .any(|key| !["argv", "cwd", "timeout_ms"].contains(&key.as_str()))
    {
        return Err("script process request has unexpected fields".into());
    }
    let values = object
        .get("argv")
        .and_then(serde_json::Value::as_array)
        .filter(|argv| !argv.is_empty() && argv.len() <= 256)
        .ok_or_else(|| "script process argv must contain 1 to 256 strings".to_owned())?;
    let argv = values
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|value| value.len() <= 32 * 1024)
                .map(str::to_owned)
                .ok_or_else(|| {
                    "script process argv entries must be strings under 32 KiB".to_owned()
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if argv[0].trim().is_empty() {
        return Err("script process executable cannot be empty".into());
    }
    let cwd = match object.get("cwd") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(path)) if !path.is_empty() && path.len() <= 4096 => {
            let path = std::path::PathBuf::from(path);
            let path = if path.is_absolute() {
                path
            } else {
                std::env::current_dir()
                    .map_err(|error| error.to_string())?
                    .join(path)
            };
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            if !path.is_dir() {
                return Err("script process cwd must be a directory".into());
            }
            Some(path)
        }
        _ => return Err("script process cwd is invalid".into()),
    };
    let timeout_ms = object
        .get("timeout_ms")
        .and_then(serde_json::Value::as_u64)
        .filter(|timeout| (100..=25_000).contains(timeout))
        .ok_or_else(|| "script process timeout must be between 100 and 25000 ms".to_owned())?;
    Ok((argv, cwd, std::time::Duration::from_millis(timeout_ms)))
}

fn run_script_process(
    request: &labonair_scripting::ScriptHostRequest,
    argv: &[String],
    cwd: Option<&std::path::Path>,
    timeout: std::time::Duration,
) -> Result<serde_json::Value, String> {
    use std::process::{Command, Stdio};
    const OUTPUT_LIMIT: usize = 1024 * 1024;
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout pipe unavailable".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "stderr pipe unavailable".to_owned())?;
    let stdout_reader = std::thread::spawn(move || read_capped_output(stdout, OUTPUT_LIMIT));
    let stderr_reader = std::thread::spawn(move || read_capped_output(stderr, OUTPUT_LIMIT));
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if request.is_cancelled() {
            terminate_script_process(&mut child);
            return Err("script process cancelled with its callback".into());
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            #[cfg(unix)]
            terminate_script_process(&mut child);
            break status;
        }
        if std::time::Instant::now() >= deadline {
            terminate_script_process(&mut child);
            return Err("script process timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let (stdout, stdout_truncated) = stdout_reader
        .join()
        .map_err(|_| "stdout reader failed".to_owned())?;
    let (stderr, stderr_truncated) = stderr_reader
        .join()
        .map_err(|_| "stderr reader failed".to_owned())?;
    Ok(serde_json::json!({
        "success": status.success(),
        "code": status.code(),
        "stdout": String::from_utf8_lossy(&stdout),
        "stderr": String::from_utf8_lossy(&stderr),
        "output_truncated": stdout_truncated || stderr_truncated,
    }))
}

fn terminate_script_process(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        let process_group = -(child.id() as i32);
        let _ = libc::kill(process_group, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn read_capped_output(mut reader: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::with_capacity(limit.min(8192));
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = limit.saturating_sub(output.len());
                truncated |= read > remaining;
                output.extend_from_slice(&buffer[..read.min(remaining)]);
            }
        }
    }
    (output, truncated)
}

fn script_command_args(
    params: &serde_json::Value,
) -> Result<
    (
        String,
        serde_json::Value,
        labonair_command_palette_core::CommandTarget,
    ),
    String,
> {
    use labonair_command_palette_core::CommandTarget;

    let object = params
        .as_object()
        .ok_or_else(|| "script command request must be an object".to_owned())?;
    if object
        .keys()
        .any(|key| !["command", "args", "target"].contains(&key.as_str()))
    {
        return Err("script command request has unexpected fields".into());
    }
    let command = object
        .get("command")
        .and_then(serde_json::Value::as_str)
        .filter(|command| !command.trim().is_empty() && command.len() <= 128)
        .ok_or_else(|| "script command name is invalid".to_owned())?
        .to_owned();
    let args = object
        .get("args")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !args.is_object() {
        return Err("script command arguments must be an object".into());
    }
    let target_value = object
        .get("target")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let target_object = target_value
        .as_object()
        .ok_or_else(|| "script command target must be an object".to_owned())?;
    if target_object
        .keys()
        .any(|key| !["space", "tab", "pane"].contains(&key.as_str()))
    {
        return Err("script command target has unexpected fields".into());
    }
    let parse_id = |name: &str| -> Result<Option<String>, String> {
        match target_object.get(name) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(value))
                if !value.trim().is_empty() && value.len() <= 256 =>
            {
                Ok(Some(value.clone()))
            }
            _ => Err(format!("script command target `{name}` is invalid")),
        }
    };
    Ok((
        command,
        args,
        CommandTarget {
            space: parse_id("space")?,
            tab: parse_id("tab")?,
            pane: parse_id("pane")?,
        },
    ))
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
    use super::{
        load_user_script, script_command_args, script_exec_args, script_workspace_list_kind,
    };

    #[test]
    fn safe_mode_skips_script_runtime_and_contributions() {
        let (contribution, runtime) = load_user_script(true);
        assert!(contribution.settings.is_empty());
        assert!(contribution.bindings.is_empty());
        assert!(runtime.is_none());
    }

    #[test]
    fn script_command_bridge_validates_args_and_explicit_targets() {
        let (command, args, target) = script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": {"lines": 20},
            "target": {"pane": "pane:1234"}
        }))
        .expect("valid command request");
        assert_eq!(command, "pane::Capture");
        assert_eq!(args, serde_json::json!({"lines": 20}));
        assert_eq!(target.pane.as_deref(), Some("pane:1234"));

        assert!(script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": [],
            "target": {}
        }))
        .is_err());
        assert!(script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": {},
            "target": {"pane": "pane:1234", "secret": "value"}
        }))
        .is_err());
    }

    #[test]
    fn script_exec_bridge_accepts_only_bounded_argv_requests() {
        let (argv, cwd, timeout) = script_exec_args(&serde_json::json!({
            "argv": ["git", "status", "--short"],
            "cwd": null,
            "timeout_ms": 1000
        }))
        .expect("valid argv request");
        assert_eq!(argv, ["git", "status", "--short"]);
        assert!(cwd.is_none());
        assert_eq!(timeout, std::time::Duration::from_secs(1));

        assert!(script_exec_args(&serde_json::json!({
            "argv": "git status",
            "cwd": null,
            "timeout_ms": 1000
        }))
        .is_err());
        assert!(script_exec_args(&serde_json::json!({
            "argv": ["git"],
            "cwd": null,
            "timeout_ms": 30000
        }))
        .is_err());
        assert!(script_exec_args(&serde_json::json!({
            "argv": ["git"],
            "cwd": null,
            "timeout_ms": 1000,
            "shell": true
        }))
        .is_err());
    }

    #[test]
    fn script_workspace_list_bridge_rejects_unexpected_fields() {
        assert_eq!(
            script_workspace_list_kind(&serde_json::json!({"kind":"pane"})),
            Ok("pane")
        );
        assert!(script_workspace_list_kind(&serde_json::json!({
            "kind":"pane",
            "target":{"pane":"pane:1234"}
        }))
        .is_err());
        assert!(script_workspace_list_kind(&serde_json::json!({"kind":"host"})).is_err());
    }

    #[test]
    fn script_process_output_is_capped_and_reports_truncation() {
        let input = std::io::Cursor::new(b"0123456789".to_vec());
        let (output, truncated) = super::read_capped_output(input, 6);
        assert_eq!(output, b"012345");
        assert!(truncated);
        let (output, truncated) =
            super::read_capped_output(std::io::Cursor::new(b"123".to_vec()), 6);
        assert_eq!(output, b"123");
        assert!(!truncated);
    }
}
