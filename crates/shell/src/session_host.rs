// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Composition of the SSH / SFTP / transfer services (ADR 0006, ADR 0007).
//!
//! Every SSH connection, SFTP session, forward and transfer job lives in the
//! background session host of `labonair-terminal-host`; the app talks to it
//! through [`DaemonServices`]. Credentials for a daemon connect are resolved from the
//! app's own hosts database and secret store.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use gpui::App;
use labonair_settings::{Settings as _, SettingsStore, TerminalSettings};
use labonair_terminal_host::protocol::TransferConfig;
use labonair_terminal_host::proxy::{shared_access, snapshot, DaemonServices, ProxyContext};
use labonair_transfers::TransferSettings;

use crate::composition::AppComposition;

fn transfer_config(settings: &TransferSettings) -> TransferConfig {
    let text = |value: &std::sync::Mutex<String>| {
        value
            .lock()
            .map(|v| v.clone())
            .unwrap_or_else(|_| "ask".into())
    };
    TransferConfig {
        max_concurrent: settings.max_concurrent.load(Ordering::Relaxed),
        chunk_size: settings.chunk_size.load(Ordering::Relaxed),
        default_conflict_resolution: text(&settings.default_conflict_resolution),
        on_folder_file_error: text(&settings.on_folder_file_error),
    }
}

/// The SSH / SFTP / transfer services of the app, over the host server. Also
/// installs the hosted-session access remote git, snippets and the MCP bridge
/// consult, and rejoins a background host that is already running.
pub(crate) fn daemon_services(composition: &AppComposition, cx: &mut App) -> DaemonServices {
    let events = composition.events().clone();
    let (db, secrets) = (composition.db().clone(), composition.secrets().clone());
    let transfer_settings = composition.transfer().settings.clone();
    let context = ProxyContext {
        bus: events,
        hosts: {
            let db = db.clone();
            Arc::new(move |host_id, route| snapshot::build(&db, &secrets, host_id, route))
        },
        transfer_config: Arc::new(move || transfer_config(&transfer_settings)),
        // The daemon records nothing in the app's database: keep the recents.
        connected: Arc::new(move |host_id| snapshot::record_connected(&db, host_id)),
    };

    // The services read the scrollback depth on every connect, from any thread.
    let scrollback = Arc::new(AtomicU32::new(5_000));
    let sync = {
        let scrollback = Arc::clone(&scrollback);
        move |cx: &App| {
            if let Some(settings) = TerminalSettings::try_get(cx) {
                scrollback.store(settings.detached_scrollback_lines(), Ordering::Relaxed);
            }
        }
    };
    sync(cx);
    if cx.has_global::<SettingsStore>() {
        cx.observe_global::<SettingsStore>(move |cx| sync(cx))
            .detach();
    }

    let services = DaemonServices::new(
        shared_access(
            labonair_filesystem::paths::data_dir(),
            Arc::new(move || scrollback.load(Ordering::Relaxed)),
        ),
        context,
    );
    composition.ssh().set_hosted(Arc::new(services.clone()));
    // Jobs and sessions that outlived the last run show up again (replay).
    let rejoin = services.clone();
    std::thread::spawn(move || rejoin.attach_running_daemon());
    services
}
