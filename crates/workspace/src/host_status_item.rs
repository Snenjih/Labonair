// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned status item for the detached session host (ADR 0006).
//! Shown only while the host is not healthy.

use gpui::{
    div, point, px, AnyElement, App, AppContext, ClickEvent, Context, Entity, IntoElement,
    ParentElement, Pixels, Point, Render, StatefulInteractiveElement, Styled, Window,
};
use labonair_panel::{StatusItem, StatusItemRegistration, StatusSide};
use labonair_terminal::{command_ids, Link};
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{button, popover, ButtonSize, ButtonVariant, Palette};

use crate::Workspace;

/// What is wrong with the host; `None` while healthy. A stopped host is not
/// reported here: the panes that lost their session show the problem screen
/// (ADR 0004); this item only indicates host-level diagnostics.
fn problem(link: &Link) -> Option<&'static str> {
    match link {
        Link::Incompatible { .. } => Some("Host incompatible"),
        Link::Unresponsive { .. } => Some("Host not responding"),
        Link::Failed(_) => Some("Host failed"),
        Link::Absent | Link::Starting | Link::Connected { .. } => None,
    }
}

struct Report {
    label: &'static str,
    link: Link,
}

pub struct HostStatusItem {
    workspace: Entity<Workspace>,
    theme: Entity<ThemeStore>,
    report: Option<Report>,
    open: Option<Point<Pixels>>,
}

impl HostStatusItem {
    fn new(
        workspace: Entity<Workspace>,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            let Ok(control) = this.update(cx, |_, cx| crate::host_sessions::host_control(cx))
            else {
                return;
            };
            let mut link = control.link();
            loop {
                let current = link.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.apply(current, cx)).is_err() {
                    return;
                }
                if link.changed().await.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            workspace,
            theme,
            report: None,
            open: None,
        }
    }

    fn apply(&mut self, link: Link, cx: &mut Context<Self>) {
        let report = problem(&link).map(|label| Report { label, link });
        let changed = report.as_ref().map(|r| (r.label, &r.link))
            != self.report.as_ref().map(|r| (r.label, &r.link));
        self.report = report;
        if self.report.is_none() {
            self.open = None;
        }
        if changed {
            cx.notify();
            // The bar decides whether this item takes a slot at all.
            self.workspace.update(cx, |_, cx| cx.notify());
        }
    }

    fn render_details(&self, report: &Report, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::from_theme(self.theme.read(cx));
        let app = env!("CARGO_PKG_VERSION");
        let host = report.link.describe();
        // A server newer than this app is never restarted from it (ADR 0006).
        let restartable = match &report.link {
            Link::Incompatible { direction, .. } => direction.can_restart(),
            _ => true,
        };
        let action = |id: &'static str,
                      label: &'static str,
                      variant: ButtonVariant,
                      command: labonair_commands_core::CommandId,
                      cx: &mut Context<Self>| {
            button(id, palette, variant, ButtonSize::Xs)
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.open = None;
                    labonair_commands::dispatch_user(cx, command, serde_json::Value::Null);
                    cx.notify();
                }))
        };
        let skew = match &report.link {
            Link::Incompatible {
                direction,
                sessions,
                ..
            } => Some(direction.notice(*sessions)),
            _ => None,
        };
        let mut notice = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .text_color(palette.fg)
            .child(report.label)
            .child(host)
            .children(skew)
            .child(format!("App version {app}"));
        let mut actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(action(
                "host-status-log",
                "Show log",
                ButtonVariant::Subtle,
                command_ids::SHOW_HOST_LOG,
                cx,
            ));
        actions = actions.child(action(
            "host-status-details",
            "Details",
            ButtonVariant::Outlined,
            command_ids::SHOW_HOST_STATUS,
            cx,
        ));
        if restartable {
            // Asks first, naming the session count.
            actions = actions.child(action(
                "host-status-restart",
                "Restart host",
                ButtonVariant::Filled,
                command_ids::RESTART_BACKGROUND_HOST,
                cx,
            ));
        }
        notice = notice.child(actions);
        notice.into_any_element()
    }
}

impl Render for HostStatusItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_status(window, cx)
    }
}

impl StatusItem for HostStatusItem {
    fn id(&self) -> &'static str {
        "host-status"
    }

    fn default_side(&self) -> StatusSide {
        StatusSide::Right
    }

    fn order(&self) -> i32 {
        35
    }

    fn group(&self) -> u32 {
        1
    }

    fn is_empty(&self, _cx: &App) -> bool {
        self.report.is_none()
    }

    fn render_status(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(report) = self.report.as_ref() else {
            return div().into_any_element();
        };
        let palette = Palette::from_theme(self.theme.read(cx));
        let details = self.open.map(|anchor| {
            let item = cx.entity();
            popover(
                point(anchor.x, anchor.y - px(8.0)),
                px(380.0),
                palette,
                move |_: &mut Window, cx: &mut App| {
                    item.update(cx, |this, cx| {
                        this.open = None;
                        cx.notify();
                    })
                },
                self.render_details(report, cx),
            )
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(
                button("host-status", palette, ButtonVariant::Info, ButtonSize::Xxs)
                    .text_color(palette.warning)
                    .child(report.label)
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.open = match this.open {
                            Some(_) => None,
                            None => Some(ev.position()),
                        };
                        cx.notify();
                    })),
            )
            .children(details)
            .into_any_element()
    }
}

pub fn registration(
    workspace: &Entity<Workspace>,
    theme: &Entity<ThemeStore>,
    cx: &mut App,
) -> StatusItemRegistration {
    let item = cx.new(|cx| HostStatusItem::new(workspace.clone(), theme.clone(), cx));
    StatusItemRegistration {
        id: item.read(cx).id(),
        default_side: item.read(cx).default_side(),
        order: item.read(cx).order(),
        group: item.read(cx).group(),
        build: std::sync::Arc::new(move |_window, _cx| {
            std::sync::Arc::new(item.clone()) as labonair_panel::AnyStatusItemHandle
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_terminal::SkewDirection;

    fn info() -> labonair_terminal::DaemonInfo {
        labonair_terminal::DaemonInfo {
            revision: 13,
            pid: 1,
            build_id: "x".into(),
            started_at: 1,
            helper_hash: None,
        }
    }

    #[test]
    fn only_unhealthy_hosts_are_reported() {
        let connected = Link::Connected {
            host: info(),
            generation: 1,
        };
        assert_eq!(problem(&connected), None);
        assert_eq!(problem(&Link::Absent), None);
        assert_eq!(problem(&Link::Starting), None);
        assert_eq!(
            problem(&Link::Unresponsive { pid: 4 }),
            Some("Host not responding")
        );
        assert_eq!(problem(&Link::Failed("x".into())), Some("Host failed"));
        let incompatible = Link::Incompatible {
            host: info(),
            sessions: 1,
            direction: SkewDirection::HostOlder,
        };
        assert_eq!(problem(&incompatible), Some("Host incompatible"));
    }
}
