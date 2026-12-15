// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings > Sessions & Host live block (ADR 0006): host status,
//! versions, uptime and compatibility, Start / Restart / Stop, and the sessions
//! living in the host with a Kill button each.
//!
//! The host is polled through [`BackgroundHostService`] (futures on the tokio
//! runtime, never on the UI thread) while the page is rendered: every render
//! of the block marks it seen, and the poll loop ends the first tick nobody
//! saw it.

use std::time::Duration;

use gpui::{point, px};

use crate::panes::generic::SectionItem;
use crate::services::{
    BackgroundHostService, BackgroundHostSession, BackgroundHostSnapshot, BackgroundHostStatus,
};
use crate::view::*;
use labonair_ui_kit::button_disabled;

/// The section that carries the live rows (the "Session host" group).
pub(crate) const SECTION: &str = "Session host";

const POLL_INTERVAL: Duration = Duration::from_secs(3);

/// Per-window state of the block.
#[derive(Default)]
pub(crate) struct HostBlock {
    snapshot: Option<BackgroundHostSnapshot>,
    info_at: Option<Point<Pixels>>,
    polling: bool,
    /// Rendered since the last poll tick.
    seen: bool,
    /// A kill / stop / restart is in flight.
    busy: bool,
}

#[derive(Clone, Copy)]
enum HostAction {
    Kill(u64),
    RemoveExited,
    Start,
    Restart,
    StopAll,
}

fn dispatch_host_command(action: HostAction, app: &mut App) -> bool {
    let command = match action {
        HostAction::Start => labonair_terminal::command_ids::START_HOST,
        HostAction::Restart => labonair_terminal::command_ids::RESTART_BACKGROUND_HOST,
        HostAction::StopAll => labonair_terminal::command_ids::QUIT_AND_STOP_ALL_SESSIONS,
        HostAction::Kill(_) | HostAction::RemoveExited => return false,
    };
    labonair_commands::dispatch_user(app, command, Value::Null);
    true
}

/// One live row of the block.
#[derive(Clone)]
pub(crate) enum HostItem {
    Status(BackgroundHostSnapshot),
    Session(HostSessionRow),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostSessionRow {
    pub id: u64,
    pub title: String,
    pub detail: String,
}

fn plural(count: usize) -> String {
    match count {
        1 => "1 session".to_string(),
        n => format!("{n} sessions"),
    }
}

/// The status line: "Not running", "Running, 3 sessions" or
/// "Incompatible (build abc), 2 sessions".
pub(crate) fn status_text(snapshot: &BackgroundHostSnapshot) -> String {
    match &snapshot.status {
        BackgroundHostStatus::NotRunning => "Not running".to_string(),
        BackgroundHostStatus::Running => {
            format!("Running, {}", plural(snapshot.sessions.len()))
        }
        BackgroundHostStatus::Unresponsive { pid } => {
            format!("Not responding (process {pid})")
        }
        BackgroundHostStatus::Failed { reason } => format!("Failed. {reason}"),
        BackgroundHostStatus::Incompatible {
            build_id,
            sessions,
            notice,
            ..
        } => {
            format!(
                "Incompatible (build {build_id}), {}. {notice}",
                plural(*sessions as usize)
            )
        }
    }
}

/// How long the host has been up; `now` and `started_at` are Unix milliseconds.
fn uptime_text(started_at: Option<u64>, now: u64) -> String {
    let Some(started_at) = started_at.filter(|at| *at > 0) else {
        return "unknown".to_string();
    };
    let minutes = now.saturating_sub(started_at) / 60_000;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => "less than a minute".to_string(),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

fn compatibility_text(status: &BackgroundHostStatus) -> &'static str {
    match status {
        BackgroundHostStatus::NotRunning => "Unavailable while the server is stopped",
        BackgroundHostStatus::Running => "Compatible; same API revision as the app",
        BackgroundHostStatus::Unresponsive { .. } => {
            "The server process does not answer; restart it to continue"
        }
        BackgroundHostStatus::Failed { .. } => "The server could not be started; try Start Server",
        BackgroundHostStatus::Incompatible {
            restartable: true, ..
        } => "Protocol incompatible; restart the server to reconnect",
        BackgroundHostStatus::Incompatible { .. } => {
            "Protocol incompatible; update Labonair to connect"
        }
    }
}

fn status_summary(snapshot: &BackgroundHostSnapshot, now: u64) -> String {
    match &snapshot.status {
        BackgroundHostStatus::Running => {
            format!(
                "Running · {} · up {}",
                plural(snapshot.sessions.len()),
                uptime_text(snapshot.started_at, now)
            )
        }
        _ => status_text(snapshot),
    }
}

fn last_component(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

fn session_row(session: &BackgroundHostSession) -> HostSessionRow {
    let title = session
        .label
        .clone()
        .filter(|label| !label.is_empty())
        .or_else(|| {
            session
                .cwd
                .as_deref()
                .map(|cwd| last_component(cwd).to_string())
        })
        .unwrap_or_else(|| format!("Session {}", session.id));
    let state = if session.exited {
        "exited"
    } else if session.attached {
        if session.attached_count > 1 {
            "shared by multiple views"
        } else {
            "attached"
        }
    } else {
        "detached"
    };
    let detail = [
        session.cwd.clone(),
        session.foreground.clone(),
        Some(state.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    HostSessionRow {
        id: session.id,
        title,
        detail,
    }
}

/// The host card followed by the sessions it owns.
pub(crate) fn items(snapshot: &BackgroundHostSnapshot) -> Vec<HostItem> {
    let mut items = vec![HostItem::Status(snapshot.clone())];
    items.extend(
        snapshot
            .sessions
            .iter()
            .map(|session| HostItem::Session(session_row(session))),
    );
    items
}

pub(crate) fn insert_host_items(items: &mut Vec<SectionItem>, live: Vec<HostItem>) {
    let mut live = live.into_iter();
    if let Some(status) = live.next() {
        items.insert(0, SectionItem::BackgroundHost(status));
        let sessions_at = items
            .iter()
            .position(|item| {
                matches!(item, SectionItem::Field(field) if field.json_path == "general.serverLifetime")
            })
            .map_or(1, |index| index + 1);
        items.splice(
            sessions_at..sessions_at,
            live.map(SectionItem::BackgroundHost),
        );
    }
}

async fn fetch(
    service: std::sync::Arc<dyn BackgroundHostService>,
    tokio: TokioHandle,
) -> Option<BackgroundHostSnapshot> {
    match tokio.spawn(service.snapshot()).await {
        Ok(Ok(snapshot)) => Some(snapshot),
        Ok(Err(error)) => {
            tracing::warn!("background host status unavailable: {error}");
            None
        }
        Err(error) => {
            tracing::warn!("background host status task failed: {error}");
            None
        }
    }
}

impl SettingsView {
    /// The live rows rendered in the "Session host" group, and (re)start the
    /// poll while they are on screen. Empty without a service (non-unix).
    pub(crate) fn background_host_items(&mut self, cx: &mut Context<Self>) -> Vec<HostItem> {
        let Some(service) = self.services.background_host() else {
            return Vec::new();
        };
        self.host.seen = true;
        if !self.host.polling {
            self.host.polling = true;
            let tokio = self.tokio.clone();
            cx.spawn(async move |this, cx| loop {
                let snapshot = fetch(service.clone(), tokio.clone()).await;
                let alive = this.update(cx, |this, cx| {
                    if snapshot.is_some() {
                        this.host.snapshot = snapshot;
                    }
                    // Repaint also marks the block seen again.
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(POLL_INTERVAL).await;
                let visible = this
                    .update(cx, |this, _| {
                        let seen = std::mem::take(&mut this.host.seen);
                        this.host.polling = seen;
                        seen
                    })
                    .unwrap_or(false);
                if !visible {
                    break;
                }
            })
            .detach();
        }
        self.host.snapshot.as_ref().map(items).unwrap_or_default()
    }

    fn run_host_action(&mut self, action: HostAction, cx: &mut Context<Self>) {
        if matches!(
            action,
            HostAction::Start | HostAction::Restart | HostAction::StopAll
        ) {
            return;
        }
        let Some(service) = self.services.background_host() else {
            return;
        };
        if self.host.busy {
            return;
        }
        self.host.info_at = None;
        self.host.busy = true;
        cx.notify();
        let tokio = self.tokio.clone();
        cx.spawn(async move |this, cx| {
            let call = match action {
                HostAction::Kill(id) => service.kill(id),
                HostAction::RemoveExited => service.remove_exited(),
                HostAction::Start | HostAction::Restart | HostAction::StopAll => return,
            };
            let result = tokio.spawn(call).await;
            let snapshot = fetch(service, tokio).await;
            let _ = this.update(cx, |this, cx| {
                this.host.busy = false;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => this.notify_error(cx, "Background host", error),
                    Err(error) => this.notify_error(cx, "Background host", error.to_string()),
                }
                if snapshot.is_some() {
                    this.host.snapshot = snapshot;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn host_button(
        &self,
        id: impl Into<SharedString>,
        label: String,
        variant: ButtonVariant,
        action: HostAction,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id = id.into();
        if self.host.busy {
            return button_disabled(id, *c, variant, ButtonSize::Xs)
                .child(label)
                .into_any_element();
        }
        let view = cx.entity();
        button(id, *c, variant, ButtonSize::Xs)
            .child(label)
            .on_click(move |_: &ClickEvent, _window, app| {
                if !dispatch_host_command(action, app) {
                    view.update(app, |this, cx| this.run_host_action(action, cx));
                }
            })
            .into_any_element()
    }

    /// The open dropdown.
    pub(crate) fn render_overlay(
        &mut self,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.pages[self.active_area].key != "sessions-host" {
            self.host.info_at = None;
        }
        self.render_dropdown(c, cx)
    }

    pub(crate) fn render_host_item(
        &mut self,
        item: &HostItem,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match item {
            HostItem::Status(snapshot) => {
                let info_button = icon_button_builder("settings-host-info", *c, IconName::Info)
                    .size(ButtonSize::IconXs)
                    .tooltip("Server version and compatibility")
                    .render()
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        this.host.info_at = match this.host.info_at {
                            Some(_) => None,
                            None => Some(event.position()),
                        };
                        cx.notify();
                    }));
                let mut buttons = h_stack()
                    .items_center()
                    .gap(c.space(6.0))
                    .child(info_button);
                if matches!(
                    snapshot.status,
                    BackgroundHostStatus::NotRunning | BackgroundHostStatus::Failed { .. }
                ) {
                    buttons = buttons.child(self.host_button(
                        "settings-host-start",
                        "Start Server".to_string(),
                        ButtonVariant::Filled,
                        HostAction::Start,
                        c,
                        cx,
                    ));
                } else if matches!(
                    snapshot.status,
                    BackgroundHostStatus::Incompatible {
                        restartable: false,
                        ..
                    }
                ) {
                    // A newer server belongs to a newer app: no Restart, no
                    // Stop (ADR 0006).
                } else {
                    if snapshot.sessions.iter().any(|s| s.exited) {
                        buttons = buttons.child(self.host_button(
                            "settings-host-remove-exited",
                            "Remove all exited sessions".to_string(),
                            ButtonVariant::OutlinedGhost,
                            HostAction::RemoveExited,
                            c,
                            cx,
                        ));
                    }
                    for (id, label, variant, action) in [
                        (
                            "settings-host-restart",
                            "Restart",
                            ButtonVariant::OutlinedGhost,
                            HostAction::Restart,
                        ),
                        (
                            "settings-host-stop",
                            "Stop Server",
                            ButtonVariant::TintedError,
                            HostAction::StopAll,
                        ),
                    ] {
                        buttons = buttons.child(self.host_button(
                            id,
                            label.to_string(),
                            variant,
                            action,
                            c,
                            cx,
                        ));
                    }
                }
                let popover = self.host.info_at.map(|anchor| {
                    let view = cx.entity();
                    labonair_ui_kit::popover(
                        point(anchor.x, anchor.y - px(8.0)),
                        px(340.0),
                        *c,
                        move |_, app| {
                            view.update(app, |this, cx| {
                                this.host.info_at = None;
                                cx.notify();
                            })
                        },
                        host_info(snapshot, *c),
                    )
                });
                div()
                    .relative()
                    .child(
                        settings_row("settings-host-status", *c, "Labonair Server")
                            .description(status_summary(snapshot, now_millis()))
                            .control(buttons),
                    )
                    .children(popover)
                    .into_any_element()
            }
            HostItem::Session(row) => settings_row(
                SharedString::from(format!("settings-host-session-{}", row.id)),
                *c,
                row.title.clone(),
            )
            .description(row.detail.clone())
            .control(self.host_button(
                SharedString::from(format!("settings-host-kill-{}", row.id)),
                "Kill".to_string(),
                ButtonVariant::TintedError,
                HostAction::Kill(row.id),
                c,
                cx,
            ))
            .into_any_element(),
        }
    }
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64)
}

fn host_info(snapshot: &BackgroundHostSnapshot, c: Palette) -> gpui::AnyElement {
    let version = v_stack()
        .gap(c.space(2.0))
        .child(
            div()
                .text_size(c.control_space(11.0))
                .text_color(c.muted)
                .child("Server version"),
        )
        .child(
            div()
                .text_size(c.control_space(12.0))
                .text_color(c.popover_fg)
                .child(snapshot.versions.clone()),
        );
    let compatibility = v_stack()
        .gap(c.space(2.0))
        .child(
            div()
                .text_size(c.control_space(11.0))
                .text_color(c.muted)
                .child("Compatibility"),
        )
        .child(
            div()
                .text_size(c.control_space(12.0))
                .text_color(c.popover_fg)
                .child(compatibility_text(&snapshot.status)),
        );
    v_stack()
        .w_full()
        .gap(c.space(10.0))
        .p(c.space(12.0))
        .child(
            div()
                .text_size(c.control_space(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c.popover_fg)
                .child("Server details"),
        )
        .child(version)
        .child(compatibility)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: u64) -> BackgroundHostSession {
        BackgroundHostSession {
            id,
            label: None,
            cwd: None,
            foreground: None,
            attached: false,
            attached_count: 0,
            exited: false,
        }
    }

    fn snapshot(
        status: BackgroundHostStatus,
        sessions: Vec<BackgroundHostSession>,
    ) -> BackgroundHostSnapshot {
        BackgroundHostSnapshot {
            status,
            versions: String::new(),
            started_at: None,
            sessions,
        }
    }

    #[test]
    fn uptime_is_unknown_without_a_start_time() {
        assert_eq!(uptime_text(None, 10), "unknown");
        assert_eq!(uptime_text(Some(0), 10), "unknown");
        assert_eq!(uptime_text(Some(1), 30_000), "less than a minute");
        assert_eq!(uptime_text(Some(1), 3_900_001), "1h 5m");
        assert_eq!(uptime_text(Some(1), 90_000_001), "1d 1h");
    }

    #[test]
    fn status_line_names_state_and_session_count() {
        let snap = |status, n| snapshot(status, (0..n).map(session).collect());
        assert_eq!(
            status_text(&snap(BackgroundHostStatus::NotRunning, 0)),
            "Not running"
        );
        assert_eq!(
            status_text(&snap(BackgroundHostStatus::Running, 1)),
            "Running, 1 session"
        );
        assert_eq!(
            status_text(&snap(BackgroundHostStatus::Unresponsive { pid: 7 }, 0)),
            "Not responding (process 7)"
        );
        assert_eq!(
            status_text(&snap(
                BackgroundHostStatus::Incompatible {
                    build_id: "abc".into(),
                    sessions: 2,
                    notice: "Update Labonair.".into(),
                    restartable: false,
                },
                2
            )),
            "Incompatible (build abc), 2 sessions. Update Labonair."
        );
    }

    #[test]
    fn an_older_app_gets_no_restart_wording() {
        let status = BackgroundHostStatus::Incompatible {
            build_id: "abc".into(),
            sessions: 2,
            notice: "Update Labonair.".into(),
            restartable: false,
        };
        assert!(compatibility_text(&status)
            .to_lowercase()
            .contains("update labonair"));
        let older_host = BackgroundHostStatus::Incompatible {
            build_id: "abc".into(),
            sessions: 2,
            notice: String::new(),
            restartable: true,
        };
        assert!(compatibility_text(&older_host).contains("restart"));
    }

    #[test]
    fn host_restart_and_quit_commands_require_confirmation() {
        let descriptors = labonair_terminal::command_provider::command_descriptors();
        for id in [
            labonair_terminal::command_ids::RESTART_BACKGROUND_HOST,
            labonair_terminal::command_ids::QUIT_AND_STOP_ALL_SESSIONS,
        ] {
            assert!(descriptors
                .iter()
                .any(|descriptor| descriptor.id == id && descriptor.confirms));
        }
    }

    #[gpui::test]
    fn restart_button_dispatches_terminal_restart_background_host(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        let calls = Rc::new(Cell::new(0));
        let observed = calls.clone();
        cx.update(|cx| {
            let descriptor = labonair_terminal::command_provider::command_descriptors()
                .into_iter()
                .find(|descriptor| {
                    descriptor.id == labonair_terminal::command_ids::RESTART_BACKGROUND_HOST
                })
                .expect("restart command descriptor");
            let mut commands = labonair_commands::Commands::default();
            commands
                .register(
                    descriptor,
                    Rc::new(move |_, _| {
                        observed.set(observed.get() + 1);
                        gpui::Task::ready(Ok(Value::Null))
                    }),
                )
                .expect("restart command registers");
            cx.set_global(commands);
            cx.set_global(labonair_commands::CommandServices::default());
            assert!(dispatch_host_command(HostAction::Restart, cx));
        });
        cx.run_until_parked();
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn session_rows_show_label_or_directory_process_and_state() {
        let row = session_row(&BackgroundHostSession {
            label: Some("build".into()),
            cwd: Some("/work/app".into()),
            foreground: Some("cargo".into()),
            attached: true,
            attached_count: 3,
            ..session(7)
        });
        assert_eq!(row.title, "build");
        assert_eq!(row.detail, "/work/app · cargo · shared by multiple views");

        let row = session_row(&BackgroundHostSession {
            cwd: Some("/work/app/".into()),
            exited: true,
            ..session(8)
        });
        assert_eq!(row.title, "app");
        assert_eq!(row.detail, "/work/app/ · exited");

        let row = session_row(&session(9));
        assert_eq!(row.title, "Session 9");
        assert_eq!(row.detail, "detached");
    }

    #[test]
    fn items_are_the_host_card_followed_by_sessions() {
        let items = items(&snapshot(
            BackgroundHostStatus::Running,
            vec![session(1), session(2)],
        ));
        assert_eq!(items.len(), 3);
        assert!(matches!(items[0], HostItem::Status(_)));
        assert!(matches!(&items[1], HostItem::Session(row) if row.id == 1));
        assert!(matches!(&items[2], HostItem::Session(row) if row.id == 2));
        let stopped = super::items(&snapshot(BackgroundHostStatus::NotRunning, Vec::new()));
        assert_eq!(stopped.len(), 1);
    }

    #[test]
    fn host_card_precedes_lifetime_and_sessions_follow_it() {
        let lifetime = crate::schema::all_fields()
            .into_iter()
            .find(|field| field.json_path == "general.serverLifetime")
            .unwrap();
        let status = HostItem::Status(BackgroundHostSnapshot {
            status: BackgroundHostStatus::NotRunning,
            versions: "App version 1.0".into(),
            started_at: None,
            sessions: Vec::new(),
        });
        let session = HostItem::Session(HostSessionRow {
            id: 1,
            title: "build".into(),
            detail: "detached".into(),
        });
        let mut items = vec![SectionItem::Field(lifetime)];

        insert_host_items(&mut items, vec![status, session]);

        assert!(matches!(
            items.as_slice(),
            [
                SectionItem::BackgroundHost(HostItem::Status(_)),
                SectionItem::Field(field),
                SectionItem::BackgroundHost(HostItem::Session(_)),
            ] if field.json_path == "general.serverLifetime"
        ));
    }

    #[test]
    fn lifetime_choices_share_a_row_with_their_explanation() {
        let field = crate::schema::all_fields()
            .into_iter()
            .find(|field| field.json_path == "general.serverLifetime")
            .expect("server lifetime setting");
        assert_eq!(
            field.meta.control_layout,
            crate::schema::FieldControlLayout::Trailing
        );
    }

    #[test]
    fn host_card_summary_keeps_uptime_and_session_count_together() {
        let mut snapshot = snapshot(BackgroundHostStatus::Running, vec![session(1), session(2)]);
        snapshot.started_at = Some(1);
        assert_eq!(
            status_summary(&snapshot, 3_900_001),
            "Running · 2 sessions · up 1h 5m"
        );
    }
}
