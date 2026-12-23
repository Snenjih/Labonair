// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Labonair desktop app entry point: sets up logging, user scripting and the
//! automation hub, then opens the native GPUI window hosting `labonair-shell`.

use gpui::{
    point, prelude::*, px, size, App, Application, Bounds, TitlebarOptions, WindowBounds,
    WindowOptions,
};

use gpui_component::Root;

mod dock_icon;
use labonair_shell::{window_state, AppComposition, AppShell};
use tracing_subscriber::EnvFilter;

/// Keeps the dedicated Lua worker and watched entry point alive for the app.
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
    let (script_contribution, script_runtime) = labonair_scripting_ui::load(safe_mode);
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
        labonair_shell::keymap_loader::init_script_keymap(cx, script_bindings.clone());
        labonair_scripting_ui::install(
            cx,
            script_runtime.clone(),
            automation_events.clone(),
            std::rc::Rc::new(labonair_shell::ShellScriptSink),
        );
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
                    labonair_scripting_ui::report_initial_error(cx);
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
        labonair_scripting_ui::start_host_pump(cx);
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
