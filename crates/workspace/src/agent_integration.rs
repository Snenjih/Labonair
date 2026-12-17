// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Agent integrations: per-pane CLI recognition, status polling, tab badges
//! and completion notifications. Heuristics live in `labonair_terminal::agent`.

use std::time::{Duration, Instant};

use gpui::{
    div, px, Animation, AnimationExt, AnyElement, Context, IntoElement, ParentElement, Styled,
};
use labonair_notifications::AlertSound;
use labonair_terminal::agent::{classify, Agent, AgentStatus, Raw, Tracker};
use labonair_ui_kit::{indicator, IconName, IndicatorSize, Palette};

use labonair_settings::{AgentAlertStatus, Settings as _, TerminalSettings};

use crate::Workspace;

const PANE_TARGET_PREFIX: &str = "pane:";

/// OS-notification click target identifying a terminal pane.
pub(crate) fn encode_pane_target(pane: crate::pane::PaneId) -> String {
    format!("{PANE_TARGET_PREFIX}{pane}")
}

pub(crate) fn decode_pane_target(target: &str) -> Option<crate::pane::PaneId> {
    target.strip_prefix(PANE_TARGET_PREFIX)?.parse().ok()
}

pub(crate) const OPEN_RESULT_ACTION: &str = "agent.open-result";

/// The configurable alert status behind a displayed status. Working only has
/// the always-on spinner badge.
fn alert_status(status: AgentStatus) -> Option<AgentAlertStatus> {
    match status {
        AgentStatus::Working => None,
        AgentStatus::NeedsInput => Some(AgentAlertStatus::NeedsInput),
        AgentStatus::Done => Some(AgentAlertStatus::Done),
    }
}

fn urgency(status: AgentStatus) -> u8 {
    match status {
        AgentStatus::NeedsInput => 3,
        AgentStatus::Working => 2,
        AgentStatus::Done => 1,
    }
}

fn pane_badge_status(agent: Option<&AgentPane>, done_pending: bool) -> Option<AgentStatus> {
    agent
        .and_then(|agent| agent.status)
        .filter(|status| *status != AgentStatus::Done)
        .or_else(|| done_pending.then_some(AgentStatus::Done))
}

fn done_badge_pending(tab: Option<u64>, active_tab: Option<u64>) -> bool {
    tab.is_some() && tab != active_tab
}

fn screen_refresh_required(
    is_ssh: bool,
    screen_changed: bool,
    tracking_candidate: Option<Agent>,
    same_tracker: bool,
) -> bool {
    (is_ssh && screen_changed)
        || (tracking_candidate.is_some() && (screen_changed || !same_tracker))
}

/// The most urgent status that may show a tab badge.
fn badge_status(
    statuses: impl Iterator<Item = AgentStatus>,
    settings: Option<&TerminalSettings>,
) -> Option<AgentStatus> {
    statuses
        .filter(|status| {
            alert_status(*status)
                .zip(settings)
                .is_none_or(|(status, s)| s.agent_alerts(status).tab_badge)
        })
        .max_by_key(|status| urgency(*status))
}

/// Live agent state of one terminal pane.
pub(crate) struct AgentPane {
    pub agent: Agent,
    pub status: Option<AgentStatus>,
    raw: Raw,
    tracker: Tracker,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AgentRecognition {
    icon: Option<Agent>,
    status: Option<Agent>,
}

impl AgentRecognition {
    fn new(agent: Option<Agent>, status_enabled: impl Fn(Agent) -> bool) -> Self {
        Self {
            icon: agent,
            status: agent.filter(|agent| status_enabled(*agent)),
        }
    }
}

fn detect_agent(
    process_name: Option<&str>,
    title: &str,
    is_ssh: bool,
    screen_tail: &[String],
) -> Option<Agent> {
    match process_name {
        Some(name) => Agent::detect_process(name, title),
        None if is_ssh => Agent::detect_screen(title, screen_tail),
        None => Agent::detect_title(title),
    }
}

const SPINNER_DOTS: [(f32, f32); 8] = [
    (0.0, 0.0),
    (3.5, 0.0),
    (7.0, 0.0),
    (7.0, 7.0),
    (7.0, 14.0),
    (3.5, 14.0),
    (0.0, 14.0),
    (0.0, 7.0),
];

fn spinner(c: &Palette) -> AnyElement {
    let color = c.fg;
    div()
        .relative()
        .w(px(9.0))
        .h(px(16.0))
        .children(SPINNER_DOTS.into_iter().enumerate().map(|(index, (x, y))| {
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(2.0))
                .bg(color.opacity(0.24))
                .with_animation(
                    ("agent-spinner", index),
                    Animation::new(Duration::from_millis(800)).repeat(),
                    move |dot, delta| {
                        let lit = ((delta * SPINNER_DOTS.len() as f32).floor() as usize)
                            .min(SPINNER_DOTS.len() - 1)
                            == index;
                        dot.bg(color.opacity(if lit { 1.0 } else { 0.24 }))
                    },
                )
        }))
        .into_any_element()
}

/// Status badge after the tab title: eight-dot spinner / yellow "!" / blue dot.
pub(crate) fn badge(status: AgentStatus, c: &Palette) -> AnyElement {
    match status {
        AgentStatus::Working => spinner(c),
        AgentStatus::NeedsInput => IconName::Warning
            .svg(c.warning)
            .size(gpui::px(13.0))
            .into_any_element(),
        AgentStatus::Done => indicator(IndicatorSize::Xs, c.info).into_any_element(),
    }
}

impl Workspace {
    /// The status badge of a tab, honouring `agentStatusAlerts.*.tabBadge`.
    pub(crate) fn tab_agent_badge(&self, tab_id: u64, cx: &gpui::App) -> Option<AgentStatus> {
        let panes = self.layouts.get(&tab_id)?.leaves();
        let statuses = panes
            .iter()
            .filter_map(|pane| self.panes.record(*pane))
            .filter_map(|record| {
                pane_badge_status(record.agent.as_ref(), record.agent_done_pending)
            });
        badge_status(statuses, TerminalSettings::try_get(cx))
    }

    pub(crate) fn acknowledge_agent_badges(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if self.active_pane(cx).map(|(active_tab, _)| active_tab) != Some(tab_id) {
            return;
        }
        let mut changed = false;
        if let Some(layout) = self.layouts.get(&tab_id) {
            for pane in layout.leaves() {
                if let Some(record) = self.panes.existing_mut(pane) {
                    changed |= std::mem::replace(&mut record.agent_done_pending, false);
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Poll foreground process identity every 200 ms. Screen classification is
    /// refreshed only when terminal output or its title changes.
    pub(crate) fn sync_agents(&mut self, cx: &mut Context<Self>) {
        let settings = labonair_settings::TerminalSettings::try_get(cx).cloned();
        let enabled = |a: Agent| {
            settings
                .as_ref()
                .is_none_or(|s| s.agent_integration_enabled(a.key()))
        };
        let mut changed = false;
        let mut alerts = Vec::new();
        let ids: Vec<_> = self.panes.terminals().map(|(id, _)| id).collect();
        for id in ids {
            let Some(view) = self.panes.terminal(id).map(|e| e.view.read(cx)) else {
                continue;
            };
            // Foreground program (node, python, htop ...): drives icon and label.
            let foreground = view.handle().foreground_process();
            let foreground_name = foreground.as_ref().map(|process| process.name.clone());
            let previous_name = std::mem::replace(
                &mut self.panes.record_mut(id).foreground_name,
                foreground_name.clone(),
            );
            if previous_name != foreground_name {
                changed = true;
                let identity = self
                    .tab_of_pane(id)
                    .map(|tab| self.automation_identity(id, tab, cx))
                    .unwrap_or_else(|| labonair_automation_core::EventIdentity {
                        pane: Some(self.public_pane_id(id)),
                        ..Default::default()
                    });
                self.automation_events.publish(
                    labonair_automation_core::EventKind::TerminalProcessChanged {
                        name: foreground_name,
                    },
                    identity,
                );
            }
            let shell_title = view.shell_title().unwrap_or_default();
            let label = foreground
                .as_ref()
                .and_then(|p| crate::program_label::program_label(&p.name, &shell_title));
            changed |=
                std::mem::replace(&mut self.panes.record_mut(id).program_name, label) != label;
            // SSH panes have no foreground process: fall back to the screen.
            let is_ssh = self
                .panes
                .record(id)
                .is_some_and(|record| record.ssh.is_some());
            let screen_revision = view.screen_revision();
            let screen_changed = self
                .panes
                .record(id)
                .is_none_or(|record| record.agent_screen_revision != Some(screen_revision));
            let process_name = foreground.as_ref().map(|process| process.name.as_str());
            let title_agent = detect_agent(process_name, &shell_title, false, &[]);
            let previous_icon = self.panes.record(id).and_then(|record| record.agent_icon);
            let status_candidate = title_agent.or_else(|| {
                (is_ssh && process_name.is_none())
                    .then_some(previous_icon)
                    .flatten()
            });
            let tracking_candidate = status_candidate.filter(|agent| enabled(*agent));
            let existing_agent = self
                .panes
                .record(id)
                .and_then(|record| record.agent.as_ref());
            let same_tracker = tracking_candidate
                .is_some_and(|agent| existing_agent.is_some_and(|entry| entry.agent == agent));
            let read_screen =
                screen_refresh_required(is_ssh, screen_changed, tracking_candidate, same_tracker);
            let screen_tail = read_screen.then(|| view.recent_lines(30));
            let detected_agent = if is_ssh && process_name.is_none() {
                screen_tail.as_deref().map_or_else(
                    || title_agent.or(previous_icon),
                    |tail| detect_agent(None, &shell_title, true, tail),
                )
            } else {
                title_agent
            };
            let recognition = AgentRecognition::new(detected_agent, enabled);
            let record = self.panes.record_mut(id);
            record.agent_screen_revision = Some(screen_revision);
            if record.agent_icon != recognition.icon {
                record.agent_icon = recognition.icon;
                changed = true;
            }
            let agent = recognition.status;
            let Some(agent) = agent else {
                if let Some(previous) = self.panes.record_mut(id).agent.take() {
                    changed = true;
                    if previous.status.is_some() {
                        let identity = self
                            .tab_of_pane(id)
                            .map(|tab| self.automation_identity(id, tab, cx))
                            .unwrap_or_else(|| labonair_automation_core::EventIdentity {
                                pane: Some(self.public_pane_id(id)),
                                ..Default::default()
                            });
                        self.automation_events.publish(
                            labonair_automation_core::EventKind::AgentStatusChanged {
                                agent: previous.agent.key().to_owned(),
                                status: "stopped".to_owned(),
                            },
                            identity,
                        );
                    }
                }
                if recognition.icon.is_some() {
                    changed |=
                        std::mem::replace(&mut self.panes.record_mut(id).agent_done_pending, false);
                }
                continue;
            };
            let raw = screen_tail.as_deref().map_or_else(
                || {
                    self.panes
                        .record(id)
                        .and_then(|record| record.agent.as_ref())
                        .filter(|entry| entry.agent == agent)
                        .map_or_else(|| classify(&shell_title, &[]), |entry| entry.raw)
                },
                |tail| classify(&shell_title, tail),
            );
            let (status, done, previous_status, asks) = {
                let entry = self.panes.record_mut(id).agent.get_or_insert_with(|| {
                    changed = true;
                    AgentPane {
                        agent,
                        status: None,
                        raw,
                        tracker: Tracker::default(),
                    }
                });
                if entry.agent != agent {
                    *entry = AgentPane {
                        agent,
                        status: None,
                        raw,
                        tracker: Tracker::default(),
                    };
                    changed = true;
                }
                entry.raw = raw;
                let previous_status = entry.status;
                let (status, done) = entry.tracker.update(raw);
                let asks = status == Some(AgentStatus::NeedsInput) && previous_status != status;
                changed |= previous_status != status;
                entry.status = status;
                (status, done, previous_status, asks)
            };
            if status == Some(AgentStatus::Done) && done {
                let active_tab = self.active_pane(cx).map(|(tab, _)| tab);
                let tab = self.tab_of_pane(id);
                let pending = done_badge_pending(tab, active_tab);
                changed |=
                    std::mem::replace(&mut self.panes.record_mut(id).agent_done_pending, pending)
                        != pending;
            } else if status.is_some_and(|status| status != AgentStatus::Done) {
                changed |=
                    std::mem::replace(&mut self.panes.record_mut(id).agent_done_pending, false);
            }
            let status_change = (previous_status != status)
                .then_some(status)
                .flatten()
                .map(|status| (agent, status));
            if let Some((agent, status)) = status_change {
                let identity = self
                    .tab_of_pane(id)
                    .map(|tab| self.automation_identity(id, tab, cx))
                    .unwrap_or_else(|| labonair_automation_core::EventIdentity {
                        pane: Some(self.public_pane_id(id)),
                        ..Default::default()
                    });
                let status = match status {
                    AgentStatus::Working => "working",
                    AgentStatus::NeedsInput => "needs_input",
                    AgentStatus::Done => "done",
                };
                self.automation_events.publish(
                    labonair_automation_core::EventKind::AgentStatusChanged {
                        agent: agent.key().to_owned(),
                        status: status.to_owned(),
                    },
                    identity,
                );
            }
            if asks {
                alerts.push((id, agent, AgentAlertStatus::NeedsInput));
            }
            if done {
                alerts.push((id, agent, AgentAlertStatus::Done));
            }
        }
        self.sync_agent_keep_awake(settings.as_ref());
        for (pane_id, agent, status) in alerts {
            if let Some(settings) = settings.as_ref() {
                let channels = settings.agent_alerts(status);
                if channels.sound {
                    let sound = match status {
                        AgentAlertStatus::NeedsInput => AlertSound::NeedsInput,
                        AgentAlertStatus::Done => AlertSound::Done,
                    };
                    labonair_notifications::play_alert_sound(sound, settings.agent_alert_volume());
                }
                if !channels.notification {
                    continue;
                }
            } else if status != AgentAlertStatus::Done {
                continue;
            }
            self.publish_agent_notification(pane_id, agent, status, cx);
        }
        let badged = self
            .panes
            .records()
            .filter_map(|(_, r)| r.agent.as_ref())
            .filter_map(|a| alert_status(a.status?))
            .filter(|status| {
                settings
                    .as_ref()
                    .is_some_and(|s| s.agent_alerts(*status).dock_badge)
            })
            .count();
        self.agent_dock_badge.set(badged);
        if changed {
            cx.notify();
        }
    }

    fn publish_agent_notification(
        &mut self,
        pane_id: crate::pane::PaneId,
        agent: Agent,
        status: AgentAlertStatus,
        cx: &mut Context<Self>,
    ) {
        use labonair_notifications::Notification;
        let title = agent.label();
        let (notification, body, key, action) = match status {
            AgentAlertStatus::NeedsInput => {
                let body = "Needs your input";
                (
                    Notification::problem_titled(&crate::problems::OPERATION_WARNING, title, body),
                    body,
                    "needs-input",
                    "Show agent",
                )
            }
            AgentAlertStatus::Done => {
                let body = "Finished its work";
                (
                    Notification::success(title, body),
                    body,
                    "finished",
                    "Open result",
                )
            }
        };
        if cx.active_window().is_none() {
            labonair_notifications::notify_os_with_target(
                title,
                body,
                Some(&encode_pane_target(pane_id)),
            );
        }
        self.publish_pane_notification(
            pane_id,
            notification
                .source("agent")
                .dedupe_key(format!("agent:{key}:{pane_id:?}"))
                .action(OPEN_RESULT_ACTION, action)
                .toast_for(Duration::from_secs(8)),
            cx,
        );
    }

    fn sync_agent_keep_awake(&mut self, settings: Option<&labonair_settings::TerminalSettings>) {
        let enabled = settings.is_some_and(|settings| settings.agent_integration_keep_awake());
        if !enabled {
            self.agent_keep_awake.set_active(false);
            self.agent_keep_awake_until = None;
            return;
        }

        let active = self
            .panes
            .records()
            .filter_map(|(_, r)| r.agent.as_ref())
            .any(|agent| agent.status != Some(AgentStatus::Done));
        let now = Instant::now();
        if active {
            self.agent_keep_awake_until = None;
            self.agent_keep_awake.set_active(true);
            return;
        }

        if !self.agent_keep_awake.is_active() {
            self.agent_keep_awake_until = None;
            return;
        }
        let cooldown = settings
            .map(|settings| {
                Duration::from_secs(
                    u64::from(settings.agent_integration_keep_awake_cooldown_minutes()) * 60,
                )
            })
            .unwrap_or_default();
        let deadline = *self
            .agent_keep_awake_until
            .get_or_insert_with(|| now + cooldown);
        if now >= deadline {
            self.agent_keep_awake.set_active(false);
            self.agent_keep_awake_until = None;
        }
    }
}

#[cfg(test)]
mod target_tests {
    use super::*;
    use labonair_settings::SettingsContent;

    #[test]
    fn tab_badge_skips_disabled_statuses() {
        use AgentStatus::{Done, NeedsInput, Working};
        let content = SettingsContent {
            terminal: serde_json::from_str(
                r#"{"agentStatusAlerts":{"needsInput":{"tabBadge":false}}}"#,
            )
            .unwrap(),
            ..Default::default()
        };
        let settings = TerminalSettings::from_settings(&content);
        let all = || [Done, NeedsInput, Working].into_iter();
        assert_eq!(badge_status(all(), None), Some(NeedsInput));
        assert_eq!(badge_status(all(), Some(&settings)), Some(Working));
        assert_eq!(
            badge_status([NeedsInput].into_iter(), Some(&settings)),
            None
        );
    }

    #[test]
    fn completion_badge_requires_a_pending_background_completion() {
        let finished = AgentPane {
            agent: Agent::ClaudeCode,
            status: Some(AgentStatus::Done),
            raw: Raw::Idle,
            tracker: Tracker::default(),
        };
        assert_eq!(pane_badge_status(Some(&finished), false), None);
        assert_eq!(
            pane_badge_status(Some(&finished), true),
            Some(AgentStatus::Done)
        );
        assert!(!done_badge_pending(Some(7), Some(7)));
        assert!(done_badge_pending(Some(7), Some(8)));
        assert!(!done_badge_pending(None, Some(8)));
    }

    #[test]
    fn a_newly_enabled_screen_detected_agent_refreshes_its_status_lines() {
        assert!(screen_refresh_required(
            true,
            false,
            Some(Agent::ClaudeCode),
            false
        ));
        assert!(!screen_refresh_required(
            true,
            false,
            Some(Agent::ClaudeCode),
            true
        ));
    }

    #[test]
    fn disabled_status_tracking_keeps_the_agent_tab_icon() {
        use crate::pane_kind::PaneKind;
        use crate::tab_icons::{TabIconQuery, TabIconRegistry};

        let recognition = AgentRecognition::new(Some(Agent::ClaudeCode), |_| false);
        assert_eq!(recognition.status, None);

        let mut query = TabIconQuery::new(PaneKind::Terminal);
        query.agent = recognition.icon;
        assert_eq!(
            TabIconRegistry::builtin().resolve(&query).path(),
            "tabs/agent-claude.svg"
        );
    }

    #[test]
    fn versioned_claude_process_identity_gets_the_claude_tab_icon() {
        use crate::pane_kind::PaneKind;
        use crate::tab_icons::{TabIconQuery, TabIconRegistry};

        let agent = detect_agent(Some("2.1.345"), "✳ Claude Code", false, &[]);
        assert_eq!(agent, Some(Agent::ClaudeCode));

        let recognition = AgentRecognition::new(agent, |_| false);
        let mut query = TabIconQuery::new(PaneKind::Terminal);
        query.agent = recognition.icon;
        assert_eq!(
            TabIconRegistry::builtin().resolve(&query).path(),
            "tabs/agent-claude.svg"
        );
    }

    #[test]
    fn local_agent_title_is_recognized_without_a_foreground_process() {
        assert_eq!(
            detect_agent(None, "✳ Claude Code v2.1.345", false, &[]),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(detect_agent(Some("vim"), "Claude Code", false, &[]), None);
        assert_eq!(
            detect_agent(None, "~/Claude Code project", false, &[]),
            None
        );
    }

    #[test]
    fn pane_target_roundtrips() {
        assert_eq!(decode_pane_target(&encode_pane_target(42)), Some(42));
        assert_eq!(decode_pane_target("file:/x"), None);
        assert_eq!(decode_pane_target("pane:x"), None);
    }
}
