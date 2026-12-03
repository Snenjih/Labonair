// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Adapter from the Terminal owner's event vocabulary to public automation events.

use labonair_automation_core::EventKind;
use labonair_terminal_core::TerminalEvent;

/// Convert terminal events to the public event contract.
///
/// The OSC 133 command text is deliberately discarded: commands can contain
/// tokens and credentials, and resume command lines must never enter events.
pub fn event_kind(event: &TerminalEvent) -> Option<EventKind> {
    event_kind_with_duration(event, None)
}

pub fn event_kind_with_duration(
    event: &TerminalEvent,
    duration_ms: Option<u64>,
) -> Option<EventKind> {
    Some(match event {
        TerminalEvent::Title(title) => EventKind::TerminalTitleChanged {
            title: title.clone(),
        },
        TerminalEvent::ResetTitle => return None,
        TerminalEvent::Cwd(cwd) => EventKind::TerminalCwdChanged { cwd: cwd.clone() },
        TerminalEvent::PromptStart | TerminalEvent::PromptEnd => return None,
        TerminalEvent::CommandStart(_) => EventKind::TerminalCommandStarted,
        TerminalEvent::CommandFinished(exit_code) => EventKind::TerminalCommandFinished {
            exit_code: *exit_code,
            duration_ms,
        },
        TerminalEvent::Bell => EventKind::TerminalBell,
        TerminalEvent::Exit => EventKind::TerminalExited { exit_code: None },
        TerminalEvent::ChildExit(exit_code) => EventKind::TerminalExited {
            exit_code: Some(*exit_code),
        },
        TerminalEvent::Wakeup
        | TerminalEvent::MouseCursorDirty
        | TerminalEvent::ClipboardStore(_)
        | TerminalEvent::ProgramResume(_)
        | TerminalEvent::ProgramResumeRejected { .. } => return None,
        TerminalEvent::Notification(notification) => EventKind::TerminalNotification {
            title: notification
                .title
                .clone()
                .unwrap_or_else(|| "Terminal notification".to_owned()),
            body: notification.body.clone(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_command_events_never_publish_command_text() {
        let event = event_kind(&TerminalEvent::CommandStart(Some(
            "agent --resume secret-token".into(),
        )))
        .expect("command boundary is public");
        assert_eq!(event.name(), "terminal.command_started");
        let serialized = format!("{event:?}");
        assert!(!serialized.contains("secret-token"));
        assert!(!serialized.contains("resume"));
    }

    #[test]
    fn local_and_detached_terminal_events_share_the_same_adapter() {
        let local = TerminalEvent::Cwd("/tmp/project".into());
        let detached = TerminalEvent::Cwd("/tmp/project".into());
        assert_eq!(event_kind(&local), event_kind(&detached));
    }

    #[test]
    fn clipboard_contents_are_never_published() {
        assert!(event_kind(&TerminalEvent::ClipboardStore("secret".into())).is_none());
    }

    #[test]
    fn program_resume_arguments_never_enter_public_events() {
        assert!(event_kind(&TerminalEvent::ProgramResume(
            labonair_terminal_core::resume_protocol::ResumeReport {
                pid: 7,
                time: 1,
                argv: Some(vec!["agent".into(), "--resume=secret".into()]),
                cwd: None,
                clear: false,
            }
        ))
        .is_none());
    }

    #[test]
    fn command_duration_is_measured_without_publishing_command_text() {
        let event = event_kind_with_duration(&TerminalEvent::CommandFinished(Some(0)), Some(125))
            .expect("command completion is public");
        assert!(matches!(
            event,
            EventKind::TerminalCommandFinished {
                exit_code: Some(0),
                duration_ms: Some(125)
            }
        ));
    }
}
