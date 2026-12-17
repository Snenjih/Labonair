// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use labonair_terminal::{SessionHandle, TerminalEvent};

#[derive(Default)]
pub(crate) struct TerminalActivity {
    shell_title: Option<String>,
    screen_revision: u64,
}

impl TerminalActivity {
    pub(crate) fn new(handle: &SessionHandle) -> Self {
        Self {
            shell_title: handle
                .with(|session| session.metadata().ok().and_then(|metadata| metadata.title)),
            screen_revision: 0,
        }
    }

    pub(crate) fn observe(&mut self, events: &[TerminalEvent]) {
        let mut screen_changed = false;
        for event in events {
            match event {
                TerminalEvent::Title(title) => {
                    self.shell_title = Some(title.clone());
                    screen_changed = true;
                }
                TerminalEvent::ResetTitle => {
                    self.shell_title = None;
                    screen_changed = true;
                }
                TerminalEvent::Wakeup => screen_changed = true,
                _ => {}
            }
        }
        if screen_changed {
            self.screen_revision = self.screen_revision.wrapping_add(1);
        }
    }

    pub(crate) fn screen_changed(&mut self) {
        self.screen_revision = self.screen_revision.wrapping_add(1);
    }

    pub(crate) fn shell_title(&self) -> Option<String> {
        self.shell_title.clone()
    }

    pub(crate) fn screen_revision(&self) -> u64 {
        self.screen_revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_and_output_events_update_cached_screen_state() {
        let mut activity = TerminalActivity::default();
        activity.observe(&[TerminalEvent::Title("Claude Code".to_owned())]);
        assert_eq!(activity.shell_title().as_deref(), Some("Claude Code"));
        assert_eq!(activity.screen_revision(), 1);

        activity.observe(&[TerminalEvent::Wakeup, TerminalEvent::ResetTitle]);
        assert_eq!(activity.shell_title(), None);
        assert_eq!(activity.screen_revision(), 2);
    }
}
