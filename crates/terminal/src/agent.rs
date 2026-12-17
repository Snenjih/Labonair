// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Agent integrations: pure recognition of coding agents in a terminal and a
//! heuristic read of what they are doing. No I/O; the workspace polls the
//! foreground process, OSC title and visible tail and feeds them in here.
//!
//! Status heuristics (best effort, agents change their UI between releases):
//! * `Blocked`: the tail's last lines hold an approval / permission /
//!   question prompt (`Do you want to proceed?`, `[y/n]`, `Allow once`, ...).
//! * `Error`: a visible line starts with `error:`, `fatal:`, `failed:`, or
//!   `exception:`.
//! * `Working`: the OSC title starts with a braille spinner glyph (Claude Code
//!   animates its title while busy) or the tail shows an interrupt hint
//!   (`esc to interrupt`, `esc interrupt`, `Working (`).
//! * otherwise the agent is idle at its prompt. Idle only counts as `Done`
//!   after work was seen and idle persisted for [`IDLE_POLLS_TO_FINISH`] polls,
//!   so a freshly started agent shows no badge and flicker never notifies.

use crate::resume::normalize_process_name;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Pi,
    OpenCode,
}

impl Agent {
    /// The agent behind a foreground process name (`/opt/bin/claude-2.1.0`).
    pub fn detect(process_name: &str) -> Option<Self> {
        match normalize_process_name(process_name).as_str() {
            "claude" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "pi" => Some(Self::Pi),
            "opencode" => Some(Self::OpenCode),
            _ => None,
        }
    }

    /// Like [`Agent::detect`], plus node-wrapped agents, version-named Claude
    /// CLI executables, and interactive agent shells identified by OSC title.
    pub fn detect_process(process_name: &str, title: &str) -> Option<Self> {
        let name = normalize_process_name(process_name);
        Self::detect(&name).or_else(|| match name.as_str() {
            "node" | "bun" | "deno" => Self::detect_title(title),
            "zsh" | "bash" | "fish" | "sh" | "dash" | "nu" | "pwsh" | "elvish" | "xonsh"
            | "tcsh" | "csh" | "ksh" => Self::detect_title(title),
            _ if is_release_version_name(&name) => detect_claude_title(title),
            _ => None,
        })
    }

    /// Identify an agent from a title when the foreground process is not useful.
    pub fn detect_title(title: &str) -> Option<Self> {
        detect_claude_title(title).or_else(|| {
            let title = title
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .trim()
                .to_ascii_lowercase();
            [
                ("opencode", Self::OpenCode),
                ("openai codex", Self::Codex),
                ("codex", Self::Codex),
            ]
            .into_iter()
            .find_map(|(name, agent)| title_has_name_and_version(&title, name).then_some(agent))
        })
    }

    /// Recognise an agent from the screen alone when no foreground process is
    /// available. Local panes use their title; SSH panes may also use the tail.
    // ponytail: banner/title text match only; a stale banner left on screen
    // after the agent exited still matches. Upgrade: remote `ps` over a side
    // channel if that proves noisy.
    pub fn detect_screen(title: &str, tail: &[String]) -> Option<Self> {
        let title_agent = Self::detect_title(title);
        title_agent.or_else(|| {
            tail.iter()
                .rev()
                .filter(|l| !l.trim().is_empty())
                .take(30)
                .find_map(|line| detect_screen_line(line))
        })
    }

    /// Key used by the `agentIntegration*` settings.
    pub fn key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
        }
    }
}

fn detect_screen_line(line: &str) -> Option<Agent> {
    let line = line
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim()
        .to_ascii_lowercase();
    if line == "welcome to claude code" {
        return Some(Agent::ClaudeCode);
    }
    Agent::detect_title(line.strip_prefix("welcome to ").unwrap_or(&line))
}

fn title_has_name_and_version(title: &str, name: &str) -> bool {
    if title == name {
        return true;
    }
    let Some(suffix) = title.strip_prefix(name) else {
        return false;
    };
    let suffix = suffix
        .strip_prefix(" v")
        .or_else(|| suffix.strip_prefix(" (v").and_then(|v| v.strip_suffix(')')));
    suffix.is_some_and(|version| {
        !version.is_empty()
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
    })
}

fn is_release_version_name(name: &str) -> bool {
    name.split('.').count() >= 3
        && name
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn detect_claude_title(title: &str) -> Option<Agent> {
    let title = title.trim();
    let mut chars = title.chars();
    let first = chars.next()?;
    let marked = matches!(first, '\u{2733}' | '*') || ('\u{2800}'..='\u{28ff}').contains(&first);
    let display = if marked {
        chars.as_str().trim_start()
    } else {
        title
    }
    .to_ascii_lowercase();
    let version = |version: &str| {
        !version.is_empty()
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
    };
    (marked && display == "claude code"
        || display.strip_prefix("claude code v").is_some_and(version)
        || display
            .strip_prefix("claude code (v")
            .and_then(|v| v.strip_suffix(')'))
            .is_some_and(version))
    .then_some(Agent::ClaudeCode)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentStatus {
    Working,
    Blocked,
    Error,
    Done,
}

/// Raw reading of one poll before debounce.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Raw {
    Working,
    Blocked,
    Error,
    Idle,
}

const INPUT_HINTS: &[&str] = &[
    "do you want to",
    "[y/n]",
    "(y/n)",
    "allow once",
    "allow always",
    "allow this",
    "allow command",
    "yes, proceed",
    "permission required",
    "requires approval",
    "needs your approval",
    "waiting for your",
];

const WORK_HINTS: &[&str] = &[
    "esc to interrupt",
    "esc interrupt",
    "ctrl+c to interrupt",
    "working (",
];

const ERROR_PREFIXES: &[&str] = &["error:", "fatal:", "failed:", "exception:"];

/// Classify one poll from the OSC title and the visible tail (any length; only
/// the last 12 non-empty lines are looked at).
pub fn classify(title: &str, tail: &[String]) -> Raw {
    let lines: Vec<String> = tail
        .iter()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(12)
        .map(|l| l.to_lowercase())
        .collect();
    let any = |hints: &[&str]| lines.iter().any(|l| hints.iter().any(|h| l.contains(h)));
    if lines.iter().any(|line| {
        let line = line.trim_start();
        ERROR_PREFIXES.iter().any(|prefix| line.starts_with(prefix))
    }) {
        return Raw::Error;
    }
    if any(INPUT_HINTS) {
        return Raw::Blocked;
    }
    let spinner = title
        .trim_start()
        .chars()
        .next()
        .is_some_and(|c| ('\u{2800}'..='\u{28FF}').contains(&c));
    if spinner || any(WORK_HINTS) {
        Raw::Working
    } else {
        Raw::Idle
    }
}

/// Polls of consecutive idleness (~1 s each) before an agent counts as done.
pub const IDLE_POLLS_TO_FINISH: u8 = 2;

/// Debounces raw readings into the displayed status and reports the single
/// poll at which an agent finished.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker {
    status: Option<AgentStatus>,
    seen_work: bool,
    idle_polls: u8,
}

impl Tracker {
    /// Displayed status (`None` = no badge) and whether this poll is the
    /// moment the agent finished.
    pub fn update(&mut self, raw: Raw) -> (Option<AgentStatus>, bool) {
        let mut finished = false;
        match raw {
            Raw::Working => {
                self.seen_work = true;
                self.idle_polls = 0;
                self.status = Some(AgentStatus::Working);
            }
            Raw::Blocked => {
                self.seen_work = true;
                self.idle_polls = 0;
                self.status = Some(AgentStatus::Blocked);
            }
            Raw::Error => {
                self.seen_work = true;
                self.idle_polls = 0;
                self.status = Some(AgentStatus::Error);
            }
            Raw::Idle => {
                self.idle_polls = self.idle_polls.saturating_add(1);
                if self.seen_work
                    && self.status != Some(AgentStatus::Error)
                    && self.idle_polls >= IDLE_POLLS_TO_FINISH
                    && self.status != Some(AgentStatus::Done)
                {
                    self.status = Some(AgentStatus::Done);
                    finished = true;
                }
            }
        }
        (self.status, finished)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detects_agents_by_process_name() {
        assert_eq!(Agent::detect("claude"), Some(Agent::ClaudeCode));
        assert_eq!(Agent::detect_process("claude", ""), Some(Agent::ClaudeCode));
        assert_eq!(
            Agent::detect_process("2.1.345", "✳ Claude Code"),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(
            Agent::detect_process("2.1.345", "Claude Code v2.1.345"),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(Agent::detect_process("2.1.345", "server v2.1.345"), None);
        assert_eq!(
            Agent::detect_process("node", "\u{2733} Claude Code"),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(Agent::detect_process("node", "server.js"), None);
        assert_eq!(Agent::detect_process("vim", "Claude Code"), None);
        assert_eq!(
            Agent::detect_process("zsh", "✳ Claude Code v2.1.345"),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(Agent::detect_process("zsh", "~/Claude Code project"), None);
        assert_eq!(
            Agent::detect("/opt/bin/Claude-2.1.0"),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(Agent::detect("codex"), Some(Agent::Codex));
        assert_eq!(Agent::detect("pi"), Some(Agent::Pi));
        assert_eq!(Agent::detect("opencode"), Some(Agent::OpenCode));
        assert_eq!(Agent::detect("vim"), None);
        assert_eq!(Agent::detect("pipx"), None);
    }

    #[test]
    fn detects_agents_from_screen_without_a_process() {
        assert_eq!(
            Agent::detect_screen("\u{2733} Claude Code", &[]),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(
            Agent::detect_screen("", &tail(&["\u{256d}\u{2500} >_ OpenAI Codex (v0.1)"])),
            Some(Agent::Codex)
        );
        assert_eq!(Agent::detect_screen("opencode", &[]), Some(Agent::OpenCode));
        assert_eq!(
            Agent::detect_screen("OpenAI Codex (v0.1)", &[]),
            Some(Agent::Codex)
        );
        assert_eq!(Agent::detect_screen("~/Claude Code project", &[]), None);
        assert_eq!(
            Agent::detect_screen("", &tail(&["Welcome to Claude Code"])),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(
            Agent::detect_screen("", &tail(&["~/Claude Code project %"])),
            None
        );
        assert_eq!(
            Agent::detect_screen("me@host: ~/claude-notes", &tail(&["$ ls"])),
            None
        );
    }

    #[test]
    fn classifies_title_and_tail() {
        assert_eq!(classify("\u{2802} Fix bug", &[]), Raw::Working);
        assert_eq!(classify("\u{2733} Claude Code", &[]), Raw::Idle);
        assert_eq!(
            classify("", &tail(&["* Thinking (esc to interrupt)"])),
            Raw::Working
        );
        assert_eq!(
            classify("", &tail(&["Do you want to proceed?", "> 1. Yes", "", ""])),
            Raw::Blocked
        );
        assert_eq!(
            classify("\u{2802} x", &tail(&["Allow once?"])),
            Raw::Blocked
        );
        assert_eq!(classify("", &tail(&["> ", ""])), Raw::Idle);
    }

    #[test]
    fn error_marker_only_matches_complete_line_prefix() {
        for line in [
            "error: request failed",
            "FATAL: could not start",
            "  Failed: exit code 1",
            "EXCEPTION: invalid response",
        ] {
            assert_eq!(classify("", &tail(&[line])), Raw::Error, "{line}");
        }
        for line in [
            "the error: was descriptive text",
            "Error occurred while parsing",
            "✕ error: decorative prefix",
            "let exception: Error = err;",
        ] {
            assert_eq!(classify("", &tail(&[line])), Raw::Idle, "{line}");
        }
    }

    #[test]
    fn blocked_prompts_use_blocked_raw_state() {
        let raw = classify("", &tail(&["Do you want to proceed?", "[y/n]"]));
        assert_eq!(raw, Raw::Blocked);
        assert_eq!(
            Tracker::default().update(raw),
            (Some(AgentStatus::Blocked), false)
        );
    }

    #[test]
    fn tracker_emits_done_after_two_idle_polls() {
        let mut t = Tracker::default();
        assert_eq!(t.update(Raw::Idle), (None, false));
        assert_eq!(t.update(Raw::Idle), (None, false));
        assert_eq!(t.update(Raw::Working), (Some(AgentStatus::Working), false));
        assert_eq!(t.update(Raw::Idle), (Some(AgentStatus::Working), false));
        assert_eq!(t.update(Raw::Blocked), (Some(AgentStatus::Blocked), false));
        assert_eq!(t.update(Raw::Idle), (Some(AgentStatus::Blocked), false));
        assert_eq!(t.update(Raw::Idle), (Some(AgentStatus::Done), true));
        assert_eq!(t.update(Raw::Idle), (Some(AgentStatus::Done), false));
        assert_eq!(t.update(Raw::Working), (Some(AgentStatus::Working), false));
    }

    #[test]
    fn tracker_retains_error_until_agent_resumes() {
        let mut tracker = Tracker::default();
        assert_eq!(
            tracker.update(Raw::Error),
            (Some(AgentStatus::Error), false)
        );
        assert_eq!(tracker.update(Raw::Idle), (Some(AgentStatus::Error), false));
        assert_eq!(tracker.update(Raw::Idle), (Some(AgentStatus::Error), false));
        assert_eq!(tracker.update(Raw::Idle), (Some(AgentStatus::Error), false));
        assert_eq!(
            tracker.update(Raw::Working),
            (Some(AgentStatus::Working), false)
        );
        assert_eq!(
            tracker.update(Raw::Idle),
            (Some(AgentStatus::Working), false)
        );
        assert_eq!(tracker.update(Raw::Idle), (Some(AgentStatus::Done), true));
    }
}
