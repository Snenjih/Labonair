// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! In-app auto-updater.
//!
//! The update dialog and its state, on top of the `labonair-updater` capability
//! crate:
//!
//! * check — fetch `latest.json`, compare versions (6 h auto-cadence, or
//!   forced from the menu / settings);
//! * install — download the artifact with a progress bar, verify its minisign
//!   signature, swap the `.app` bundle, then offer an explicit restart;
//! * every failure is surfaced through the notification system.
//!
//! The dialog has three states: available, downloading, ready.

pub mod command_provider;
mod problems;
pub mod status_item;

pub use status_item::{registration, UpdaterStatusItem};

use labonair_util::size::format_bytes;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    div, px, ClickEvent, Context, Entity, EventEmitter, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
};
use labonair_updater as updater;
use labonair_updater::AvailableUpdate;
use tokio::runtime::Handle as TokioHandle;

use labonair_activity_ui::{try_activity_center, ActivityDraft, ActivityKind};
use labonair_notifications::{notification_center, Notification, NotificationActionEvent};
use labonair_theme::{modal_scrim, store::ThemeStore};
use labonair_ui_kit::{button, ButtonSize, ButtonVariant, Palette};

const RESTART_ACTION: &str = "updater.restart";

/// Where the update flow currently is.
#[derive(Debug, Clone)]
pub enum UpdaterStatus {
    Idle,
    Checking,
    UpToDate,
    Available(AvailableUpdate),
    Downloading { downloaded: u64, total: Option<u64> },
    Ready,
    Error(String),
}

impl UpdaterStatus {
    fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdaterStatus::Checking | UpdaterStatus::Downloading { .. } | UpdaterStatus::Ready
        )
    }
}

enum InstallMsg {
    Progress { downloaded: u64, total: Option<u64> },
    Done(Result<(), String>),
}

/// The installed update wants the app restarted. The composition root runs the
/// normal quit path and relaunches the bundle only if that quit goes through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartRequested(pub PathBuf);

impl EventEmitter<RestartRequested> for UpdaterView {}

pub struct UpdaterView {
    bundle: Option<PathBuf>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    status: UpdaterStatus,
    /// Statusbar activity for the check / download in flight.
    activity: Option<u64>,
    dialog_open: bool,
    endpoint: String,
    public_key: String,
}

impl UpdaterView {
    pub fn new(tokio: TokioHandle, theme: Entity<ThemeStore>, cx: &mut Context<Self>) -> Self {
        let center = notification_center(cx);
        cx.subscribe(&center, |this, _, event: &NotificationActionEvent, cx| {
            if event.action_id == RESTART_ACTION {
                this.restart(cx);
            }
        })
        .detach();
        Self {
            bundle: updater::current_app_bundle(),
            tokio,
            theme,
            status: UpdaterStatus::Idle,
            activity: None,
            dialog_open: false,
            endpoint: updater::DEFAULT_UPDATE_ENDPOINT.to_string(),
            public_key: updater::UPDATE_PUBLIC_KEY.to_string(),
        }
    }

    pub fn status(&self) -> &UpdaterStatus {
        &self.status
    }

    /// Single write path for `status`: keeps the statusbar activity in step
    /// with the check / download / install phases.
    fn set_status(&mut self, status: UpdaterStatus, cx: &mut Context<Self>) {
        self.status = status;
        let Some(center) = try_activity_center(cx) else {
            return;
        };
        let running = match &self.status {
            UpdaterStatus::Checking => Some(("Checking for updates\u{2026}", None)),
            UpdaterStatus::Downloading { downloaded, total } => Some((
                "Downloading update\u{2026}",
                total
                    .filter(|total| *total > 0)
                    .map(|total| *downloaded as f32 / total as f32),
            )),
            UpdaterStatus::Ready => Some(("Installing update\u{2026}", None)),
            _ => None,
        };
        match (running, self.activity) {
            (Some((message, progress)), Some(id)) => center.update(cx, |center, cx| {
                center.update(id, Some(message.to_string()), progress, cx)
            }),
            (Some((message, progress)), None) => {
                let mut draft = ActivityDraft::new(ActivityKind::Package, "updater", message);
                if let Some(progress) = progress {
                    draft = draft.progress(progress);
                }
                self.activity = Some(center.update(cx, |center, cx| center.begin(draft, cx)));
            }
            (None, Some(id)) => {
                self.activity = None;
                center.update(cx, |center, cx| center.finish(id, cx));
            }
            (None, None) => {}
        }
    }

    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog_open = false;
        cx.notify();
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, UpdaterStatus::Ready) {
            return;
        }
        if let Some(bundle) = self.bundle.clone() {
            self.close_dialog(cx);
            cx.emit(RestartRequested(bundle));
            return;
        }
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::problem(
                    &crate::problems::COULD_NOT_RESTART_LABONAIR,
                    "The installed app bundle could not be found.",
                )
                .source("updater")
                .toast_for(Duration::from_secs(8)),
                cx,
            );
        });
    }

    /// Relaunch the installed bundle after this process ends, and quit.
    pub fn relaunch_on_quit(&mut self, cx: &mut Context<Self>) {
        if let Some(bundle) = &self.bundle {
            if let Err(error) = updater::relaunch_after_exit(bundle) {
                tracing::warn!(%error, "could not schedule the relaunch");
            }
        }
        cx.quit();
    }

    /// Whether the "update available / downloading / ready" dialog should be
    /// on screen. The shell mirrors this into its `ModalLayer`.
    pub fn dialog_visible(&self) -> bool {
        self.dialog_open
            && matches!(
                self.status,
                UpdaterStatus::Available(_)
                    | UpdaterStatus::Downloading { .. }
                    | UpdaterStatus::Ready
            )
    }

    /// Statusbar `updater` item click: a known update is
    /// already loaded (`Available`/`Downloading`/`Ready` — the only states
    /// that item renders in), so reopen its existing dialog instead of
    /// re-running the network check that `run_check` would otherwise start.
    pub fn open_dialog(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.status,
            UpdaterStatus::Available(_) | UpdaterStatus::Downloading { .. } | UpdaterStatus::Ready
        ) {
            self.dialog_open = true;
            cx.notify();
        } else {
            self.run_check(true, cx);
        }
    }

    /// Check for updates. `manual` (menu / settings) bypasses the 6 h backoff
    /// and always reports the outcome; the automatic startup check stays quiet
    /// unless an update is found.
    pub fn run_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.status.is_busy() {
            // A check / download is already running
            // (`checking | downloading | ready`). Resurface the dialog for a
            // manual trigger so the user sees the in-flight install.
            if manual
                && matches!(
                    self.status,
                    UpdaterStatus::Downloading { .. } | UpdaterStatus::Ready
                )
            {
                self.dialog_open = true;
                cx.notify();
            }
            return;
        }
        if !manual && !updater::should_auto_check() {
            return;
        }

        self.set_status(UpdaterStatus::Checking, cx);
        cx.notify();

        let endpoint = self.endpoint.clone();
        let task = self
            .tokio
            .spawn(async move { updater::fetch_manifest(&endpoint).await });

        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(r) => r,
                Err(e) => Err(format!("update check crashed: {e}")),
            };
            updater::record_check_now();
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(manifest) => match manifest.available() {
                        Some(update) => {
                            this.set_status(UpdaterStatus::Available(update), cx);
                            this.dialog_open = true;
                        }
                        None => {
                            this.set_status(UpdaterStatus::UpToDate, cx);
                            if manual {
                                notification_center(cx).update(cx, |c, cx| {
                                    c.push(
                                        Notification::info(
                                            "You're up to date",
                                            format!(
                                                "Labonair {} is the latest version.",
                                                updater::CURRENT_VERSION
                                            ),
                                        ),
                                        cx,
                                    );
                                });
                            }
                        }
                    },
                    Err(err) => {
                        this.set_status(UpdaterStatus::Error(err.clone()), cx);
                        if manual {
                            notification_center(cx).update(cx, |c, cx| {
                                c.push(
                                    Notification::problem(
                                        &crate::problems::UPDATE_CHECK_FAILED,
                                        err,
                                    )
                                    .source("updater")
                                    .toast_for(Duration::from_secs(8)),
                                    cx,
                                );
                            });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Download + verify + install the pending update, then relaunch.
    pub fn install(&mut self, cx: &mut Context<Self>) {
        let UpdaterStatus::Available(update) = self.status.clone() else {
            return;
        };
        self.set_status(
            UpdaterStatus::Downloading {
                downloaded: 0,
                total: None,
            },
            cx,
        );
        self.dialog_open = true;
        cx.notify();

        let public_key = self.public_key.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<InstallMsg>();
        let progress_tx = tx.clone();
        self.tokio.spawn(async move {
            let outcome = install_flow(&update, &public_key, &progress_tx).await;
            let _ = tx.send(InstallMsg::Done(outcome));
        });

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                match msg {
                    InstallMsg::Progress { downloaded, total } => {
                        let _ = this.update(cx, |this, cx| {
                            if matches!(this.status, UpdaterStatus::Downloading { .. }) {
                                this.set_status(
                                    UpdaterStatus::Downloading { downloaded, total },
                                    cx,
                                );
                                cx.notify();
                            }
                        });
                    }
                    InstallMsg::Done(Ok(())) => {
                        let _ = this.update(cx, |this, cx| {
                            this.set_status(UpdaterStatus::Ready, cx);
                            this.dialog_open = false;
                            notification_center(cx).update(cx, |center, cx| {
                                center.push(
                                    Notification::success(
                                        "Update installed",
                                        "Restart Labonair to finish updating.",
                                    )
                                    .source("updater")
                                    .action(RESTART_ACTION, "Restart now")
                                    .toast_for(Duration::from_secs(8)),
                                    cx,
                                );
                            });
                            cx.notify();
                        });
                        break;
                    }
                    InstallMsg::Done(Err(err)) => {
                        let _ = this.update(cx, |this, cx| {
                            this.set_status(UpdaterStatus::Error(err.clone()), cx);
                            this.dialog_open = false;
                            notification_center(cx).update(cx, |c, cx| {
                                c.push(
                                    Notification::problem(&crate::problems::UPDATE_FAILED, err)
                                        .source("updater")
                                        .toast_for(Duration::from_secs(8)),
                                    cx,
                                );
                            });
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }
}

async fn install_flow(
    update: &AvailableUpdate,
    public_key: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<InstallMsg>,
) -> Result<(), String> {
    let bytes = updater::download_update(&update.url, |p| {
        let _ = tx.send(InstallMsg::Progress {
            downloaded: p.downloaded,
            total: p.total,
        });
    })
    .await?;

    updater::verify_update(&bytes, &update.signature, public_key, &update.version)?;

    let bundle = updater::current_app_bundle()
        .ok_or("not running from an installed .app bundle — cannot self-update")?;
    let bytes_moved = bytes;
    tokio::task::spawn_blocking(move || updater::apply_macos_update(&bytes_moved, &bundle))
        .await
        .map_err(|e| format!("install task crashed: {e}"))?
}

/// Release-notes line for the "available" state: trimmed, capped at 120 chars
/// with an ellipsis.
fn notes_summary(notes: Option<&str>) -> String {
    match notes.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if s.chars().count() > 120 => {
            format!("{}…", s.chars().take(120).collect::<String>().trim_end())
        }
        Some(s) => s.to_string(),
        None => "A new version is ready to install.".to_string(),
    }
}

impl Render for UpdaterView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.dialog_open
            && matches!(
                self.status,
                UpdaterStatus::Available(_)
                    | UpdaterStatus::Downloading { .. }
                    | UpdaterStatus::Ready
            );
        if !visible {
            return div().into_any_element();
        }

        let t = self.theme.read(cx);
        let (fg, muted, border, card) =
            (t.foreground(), t.muted_foreground(), t.border(), t.card());
        let primary = t.primary();
        let success = t.status_success();

        let ready = matches!(self.status, UpdaterStatus::Ready);
        let downloading = matches!(self.status, UpdaterStatus::Downloading { .. });

        let (title, subtitle): (SharedString, SharedString) = match &self.status {
            UpdaterStatus::Ready => (
                "Update installed".into(),
                "Restart Labonair when you're ready.".into(),
            ),
            UpdaterStatus::Downloading { downloaded, total } => {
                let sub = match total {
                    Some(total) if *total > 0 => {
                        let pct = ((*downloaded as f64 / *total as f64) * 100.0).min(100.0);
                        format!("{:.0}% — {}", pct, format_bytes(*downloaded))
                    }
                    _ => format_bytes(*downloaded),
                };
                ("Downloading update…".into(), sub.into())
            }
            UpdaterStatus::Available(update) => (
                format!("Labonair {} is available", update.version).into(),
                notes_summary(update.notes.as_deref()).into(),
            ),
            _ => (SharedString::new_static(""), SharedString::new_static("")),
        };

        let progress_ratio = match &self.status {
            UpdaterStatus::Downloading {
                downloaded,
                total: Some(total),
            } if *total > 0 => Some((*downloaded as f32 / *total as f32).clamp(0.0, 1.0)),
            _ => None,
        };

        let icon_bg = if ready {
            primary.opacity(0.12)
        } else {
            success.opacity(0.12)
        };
        let icon_fg = if ready { primary } else { success };

        let header = div()
            .flex()
            .items_start()
            .gap_3()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .mt(px(2.0))
                    .flex_shrink_0()
                    .size_8()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(icon_bg)
                    .text_color(icon_fg)
                    .child("\u{2193}"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(2.0))
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(muted)
                            .child(subtitle),
                    ),
            );

        let progress_bar = downloading.then(|| {
            let filled = progress_ratio.unwrap_or(0.15);
            div().px_5().py_3().border_b_1().border_color(border).child(
                div().h(px(6.0)).w_full().rounded_full().bg(border).child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(primary)
                        .w(gpui::relative(filled)),
                ),
            )
        });

        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .px_5()
            .py_3()
            .children(match &self.status {
                UpdaterStatus::Available(_) => vec![
                    self.btn("updater-later", "Later", false, cx, |this, cx| {
                        this.close_dialog(cx)
                    }),
                    self.btn(
                        "updater-install",
                        "Install & restart",
                        true,
                        cx,
                        |this, cx| this.install(cx),
                    ),
                ],
                UpdaterStatus::Downloading { .. } => {
                    vec![self.btn("updater-installing", "Installing…", false, cx, |_, _| {})]
                }
                UpdaterStatus::Ready => {
                    vec![
                        self.btn("updater-later", "Later", false, cx, |this, cx| {
                            this.close_dialog(cx)
                        }),
                        self.btn("updater-restart", "Restart now", true, cx, |this, cx| {
                            this.restart(cx)
                        }),
                    ]
                }
                _ => vec![],
            });

        div()
            .id("updater-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_scrim())
            .child(
                div()
                    .id("updater-card")
                    .w(px(400.0))
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .on_click(|_, _w, cx| cx.stop_propagation())
                    .child(header)
                    .children(progress_bar)
                    .child(footer),
            )
            .into_any_element()
    }
}

impl UpdaterView {
    /// Thin wrapper over the shared [`labonair_ui_kit::button`] builder
    /// (`Xs` size; `Default` variant for primary actions, `Outline`
    /// otherwise) — replaces the hand-rolled action-button `div()`.
    fn btn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        let p = Palette::from_theme(self.theme.read(cx));
        let variant = if primary {
            ButtonVariant::Filled
        } else {
            ButtonVariant::Outlined
        };
        button(id, p, variant, ButtonSize::Xs)
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| on_click(this, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use labonair_updater::AvailableUpdate;

    fn view(cx: &mut TestAppContext) -> (Entity<UpdaterView>, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = rt.handle().clone();
        let view = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Dark));
            cx.new(|cx| UpdaterView::new(handle, theme, cx))
        });
        (view, rt)
    }

    fn sample() -> AvailableUpdate {
        AvailableUpdate {
            version: "9.9.9".into(),
            notes: Some("  Faster startup.  ".into()),
            pub_date: None,
            url: "https://example.invalid/Labonair.app.tar.gz".into(),
            signature: String::new(),
        }
    }

    #[test]
    fn bytes_format() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn notes_are_trimmed_and_capped() {
        assert_eq!(notes_summary(Some("  hi  ")), "hi");
        assert_eq!(
            notes_summary(Some("   ")),
            "A new version is ready to install."
        );
        assert_eq!(notes_summary(None), "A new version is ready to install.");
        let long = "x".repeat(200);
        let out = notes_summary(Some(&long));
        assert!(out.ends_with('…') && out.chars().count() == 121);
    }

    #[gpui::test]
    fn dialog_visibility_follows_status(cx: &mut TestAppContext) {
        let (view, _rt) = view(cx);
        view.update(cx, |v, _| assert!(!v.dialog_open));
        view.update(cx, |v, cx| {
            v.status = UpdaterStatus::Available(sample());
            v.dialog_open = true;
            cx.notify();
        });
        view.update(cx, |v, cx| v.close_dialog(cx));
        view.read_with(cx, |v, _| assert!(!v.dialog_open));
    }

    #[gpui::test]
    fn install_is_a_noop_without_a_pending_update(cx: &mut TestAppContext) {
        let (view, _rt) = view(cx);
        view.update(cx, |v, cx| v.install(cx));
        view.read_with(cx, |v, _| {
            assert!(matches!(v.status, UpdaterStatus::Idle));
        });
    }

    #[gpui::test]
    fn manual_check_while_downloading_reopens_dialog(cx: &mut TestAppContext) {
        let (view, _rt) = view(cx);
        view.update(cx, |v, cx| {
            v.status = UpdaterStatus::Downloading {
                downloaded: 10,
                total: Some(100),
            };
            v.dialog_open = false;
            v.run_check(true, cx);
        });
        view.read_with(cx, |v, _| {
            assert!(v.dialog_open);
            assert!(matches!(v.status, UpdaterStatus::Downloading { .. }));
        });
    }

    #[gpui::test]
    fn restart_asks_the_composition_root_instead_of_exiting(cx: &mut TestAppContext) {
        let (view, _rt) = view(cx);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = seen.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &RestartRequested, _| {
                sink.borrow_mut().push(event.clone())
            })
        });
        view.update(cx, |v, cx| {
            v.bundle = Some("/Applications/X.app".into());
            v.status = UpdaterStatus::Ready;
            v.dialog_open = true;
            v.restart(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            *seen.borrow(),
            [RestartRequested("/Applications/X.app".into())]
        );
        view.read_with(cx, |v, _| assert!(!v.dialog_open));
    }

    #[gpui::test]
    fn manual_check_enters_checking_state(cx: &mut TestAppContext) {
        let (view, _rt) = view(cx);
        view.update(cx, |v, cx| {
            v.endpoint = "http://127.0.0.1:0/latest.json".into();
            v.run_check(true, cx);
            assert!(matches!(v.status, UpdaterStatus::Checking));
        });
    }
}
