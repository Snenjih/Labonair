// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Program-raised notifications (OSC 9 / OSC 777, ADR 0031). The text is
//! untrusted program or remote output: it is sanitised, bounded and
//! rate-limited here, before any consumer sees it.

use std::time::{Duration, Instant};

/// Longest title, in characters.
pub const MAX_NOTIFICATION_TITLE: usize = 100;
/// Longest body, in characters.
pub const MAX_NOTIFICATION_BODY: usize = 500;
/// At most this many notifications per session within [`RATE_WINDOW`].
const RATE_LIMIT: u32 = 3;
const RATE_WINDOW: Duration = Duration::from_secs(10);

/// A sanitised notification requested by a terminal program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalNotification {
    /// `None` for OSC 9, which carries no title.
    pub title: Option<String>,
    pub body: String,
}

impl TerminalNotification {
    /// Sanitise and bound raw text; `None` when nothing visible remains.
    pub fn new(title: Option<&str>, body: &str) -> Option<Self> {
        let title = title
            .map(|t| sanitise(t, MAX_NOTIFICATION_TITLE))
            .filter(|t| !t.is_empty());
        let body = sanitise(body, MAX_NOTIFICATION_BODY);
        (title.is_some() || !body.is_empty()).then_some(Self { title, body })
    }

    /// `OSC 9 ; <payload>`. A payload whose first `;` field is all digits is a
    /// ConEmu-style subcommand (`4` progress, `9` cwd, ...), not a message.
    pub(crate) fn from_osc9(payload: &[u8]) -> Option<Self> {
        let first = payload.split(|&b| b == b';').next().unwrap_or_default();
        if first.iter().all(u8::is_ascii_digit) {
            return None;
        }
        Self::new(None, &String::from_utf8_lossy(payload))
    }

    /// `OSC 777 ; notify ; <title> ; <body>` (the body may contain `;`).
    pub(crate) fn from_osc777(payload: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(payload);
        let rest = text.strip_prefix("notify;")?;
        let (title, body) = rest.split_once(';').unwrap_or((rest, ""));
        Self::new(Some(title), body)
    }
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

fn sanitise(text: &str, max: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .filter(|&c| !c.is_control() && !is_bidi_control(c))
        .collect();
    clean.trim().chars().take(max).collect()
}

/// Fixed-window limiter; excess notifications are dropped.
#[derive(Debug, Default)]
pub(crate) struct RateLimiter {
    window_start: Option<Instant>,
    count: u32,
}

impl RateLimiter {
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        if self
            .window_start
            .is_none_or(|start| now.duration_since(start) >= RATE_WINDOW)
        {
            self.window_start = Some(now);
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
        self.count <= RATE_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TermDimensions, TerminalColors, TerminalEmulator, TerminalEvent};
    use std::sync::mpsc::sync_channel;

    fn emulator() -> TerminalEmulator {
        let (tx, _rx) = sync_channel(256);
        TerminalEmulator::new(
            TerminalColors::xterm_default(),
            TermDimensions::new(40, 5),
            tx,
        )
    }

    fn notifications(term: &mut TerminalEmulator, bytes: &[u8]) -> Vec<TerminalNotification> {
        term.feed(bytes)
            .into_iter()
            .filter_map(|e| match e {
                TerminalEvent::Notification(n) => Some(n),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn osc9_and_osc777_are_parsed_even_when_split() {
        let mut term = emulator();
        assert!(notifications(&mut term, b"\x1b]9;build ").is_empty());
        assert_eq!(
            notifications(&mut term, b"done\x07"),
            [TerminalNotification::new(None, "build done").unwrap()]
        );
        assert_eq!(
            notifications(&mut term, b"\x1b]777;notify;CI;a;b\x1b\\"),
            [TerminalNotification::new(Some("CI"), "a;b").unwrap()]
        );
    }

    #[test]
    fn subcommands_and_empty_payloads_are_ignored() {
        let mut term = emulator();
        for bytes in [
            &b"\x1b]9;4;1;50\x07"[..],
            b"\x1b]9;4\x07",
            b"\x1b]9;9;/tmp\x07",
            b"\x1b]9;\x07",
            b"\x1b]777;preexec\x07",
            b"\x1b]777;notify;;\x07",
        ] {
            assert!(notifications(&mut term, bytes).is_empty(), "{bytes:?}");
        }
        assert_eq!(notifications(&mut term, b"\x1b]9;4 tests ok\x07").len(), 1);
    }

    #[test]
    fn text_is_sanitised_and_bounded() {
        let n = TerminalNotification::new(
            Some("a\u{202e}b\u{0}\u{9b}"),
            &format!("x\ny\u{2066}{}", "z".repeat(2000)),
        )
        .unwrap();
        assert_eq!(n.title.as_deref(), Some("ab"));
        assert!(n.body.starts_with("x yz"));
        assert_eq!(n.body.chars().count(), MAX_NOTIFICATION_BODY);
    }

    #[test]
    fn rate_is_limited_per_window() {
        let mut limiter = RateLimiter::default();
        let now = Instant::now();
        for _ in 0..RATE_LIMIT {
            assert!(limiter.allow(now));
        }
        assert!(!limiter.allow(now + Duration::from_secs(1)));
        assert!(limiter.allow(now + RATE_WINDOW));
    }

    #[test]
    fn snapshots_and_persisted_scrollback_do_not_repeat_notifications() {
        let mut source = emulator();
        source.feed(b"before\x1b]9;hello\x07\x1b]777;notify;t;b\x07after");
        let snapshot = source.snapshot(&Default::default());
        assert!(notifications(&mut emulator(), &snapshot).is_empty());
        let saved = source.serialize_scrollback(None);
        assert!(notifications(&mut emulator(), saved.as_bytes()).is_empty());
    }
}
