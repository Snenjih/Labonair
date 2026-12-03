// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Resume-on-restore policy (Option D of ADR 0009): which command a restored
//! terminal pane should offer or run to re-open its former foreground program.
//!
//! The command is resolved at snapshot time and stored in the session file;
//! `terminal.resumeOnRestore` is evaluated at restore time, so changing the
//! setting between save and restore takes effect on the next restore.

use std::collections::{BTreeMap, BTreeSet};

use labonair_settings::content::terminal::ResumeOnRestore;
use labonair_terminal::resume::resume_command;

/// Banner note for a pane whose auto-run was held back by [`AutoRunGate`].
const HELD_NOTE: &str = "Not run automatically: another pane in this space already \
continues the same agent in this directory.";
const LEGACY_NOTE: &str = "Legacy process-based resume suggestions require confirmation; they are not trusted automatically.";

/// What a restoring pane does with its stored resume command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Resume {
    None,
    /// Show a one-click banner; the user decides. `note` explains a held-back
    /// auto-run.
    Offer {
        command: String,
        note: Option<&'static str>,
    },
    #[allow(dead_code)] // Constructed only after WP8 trust rules accept a report.
    /// Type the command into the fresh shell right away.
    Run(String),
}

pub(crate) fn decide(mode: ResumeOnRestore, stored: Option<&str>) -> Resume {
    let Some(command) = stored.map(str::trim).filter(|c| !c.is_empty()) else {
        return Resume::None;
    };
    match mode {
        ResumeOnRestore::Off => Resume::None,
        ResumeOnRestore::Ask => Resume::Offer {
            command: command.to_string(),
            note: None,
        },
        // Process-name/title guesses and legacy command templates are not
        // authenticated program reports. Keep them manually reviewable, but
        // do not let the old `auto` setting turn them into execution grants.
        ResumeOnRestore::Auto => Resume::Offer {
            command: command.to_string(),
            note: Some(LEGACY_NOTE),
        },
    }
}

/// The resume command to persist for a pane at snapshot time. `foreground` is
/// the name of the job holding the tty (`None` while the shell is idle), and
/// `title` the pane's OSC title (identifies a node-wrapped Claude Code).
/// Remote panes never get one, and neither does a pane without a known cwd:
/// tools like `claude --continue` resume per directory, so the re-spawned
/// shell would otherwise continue the wrong conversation.
pub(crate) fn snapshot_command(
    remote: bool,
    cwd: Option<&str>,
    foreground: Option<&str>,
    title: &str,
    user_commands: &BTreeMap<String, String>,
) -> Option<String> {
    if remote || cwd.is_none_or(|c| c.trim().is_empty()) {
        return None;
    }
    resume_command(foreground?, title, user_commands)
}

/// Whether a resume command continues the most recent session of its program
/// (`claude --continue`, `codex resume --last`). Commands that name a session
/// explicitly (`--session <id>`, `-s <id>`) are not "continue latest".
pub(crate) fn continues_latest(command: &str) -> bool {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let names_session = tokens
        .iter()
        .any(|t| *t == "-s" || t.starts_with("--session"));
    let continues = tokens
        .iter()
        .any(|t| matches!(*t, "--continue" | "-c" | "--last"));
    continues && !names_session
}

/// Lets at most one continue-latest auto-run through per (program, directory)
/// within one restore. Panes of one space restore in order; the first claims
/// the slot and the others are downgraded to a banner offer. Stopgap until
/// WP8 (Program Resume Protocol) gives each pane its own session id.
#[derive(Debug, Default)]
pub(crate) struct AutoRunGate {
    claimed: BTreeSet<(String, String)>,
}

impl AutoRunGate {
    pub(crate) fn admit(&mut self, decision: Resume, cwd: Option<&str>) -> Resume {
        let Resume::Run(command) = &decision else {
            return decision;
        };
        if !continues_latest(command) {
            return decision;
        }
        let program = command.split_whitespace().next().unwrap_or_default();
        let dir = cwd.unwrap_or_default().trim();
        let key = (program.to_string(), dir.to_string());
        if self.claimed.insert(key) {
            return decision;
        }
        Resume::Offer {
            command: command.clone(),
            note: Some(HELD_NOTE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    fn run(command: &str) -> Resume {
        Resume::Run(command.into())
    }

    fn offer(command: &str) -> Resume {
        Resume::Offer {
            command: command.into(),
            note: None,
        }
    }

    #[test]
    fn mode_decides_what_happens_to_the_stored_command() {
        let c = Some("claude --continue");
        assert_eq!(decide(ResumeOnRestore::Off, c), Resume::None);
        assert_eq!(decide(ResumeOnRestore::Ask, c), offer("claude --continue"));
        assert_eq!(
            decide(ResumeOnRestore::Auto, c),
            Resume::Offer {
                command: "claude --continue".into(),
                note: Some(LEGACY_NOTE),
            }
        );
        for mode in [ResumeOnRestore::Ask, ResumeOnRestore::Auto] {
            assert_eq!(decide(mode, None), Resume::None);
            assert_eq!(decide(mode, Some("  ")), Resume::None);
        }
    }

    #[test]
    fn snapshot_stores_the_resolved_command_only() {
        assert_eq!(
            snapshot_command(false, Some("/p"), Some("claude"), "", &none()).as_deref(),
            Some("claude --continue")
        );
        // Idle shell, or an unknown program.
        assert_eq!(snapshot_command(false, Some("/p"), None, "", &none()), None);
        assert_eq!(
            snapshot_command(false, Some("/p"), Some("vim"), "", &none()),
            None
        );
    }

    #[test]
    fn snapshot_resolves_node_wrapped_claude_from_the_title() {
        assert_eq!(
            snapshot_command(
                false,
                Some("/p"),
                Some("node"),
                "\u{2733} Claude Code",
                &none()
            )
            .as_deref(),
            Some("claude --continue")
        );
        assert_eq!(
            snapshot_command(false, Some("/p"), Some("node"), "server.js", &none()),
            None
        );
    }

    #[test]
    fn snapshot_skips_remote_and_cwd_less_panes() {
        assert_eq!(
            snapshot_command(true, Some("/p"), Some("claude"), "", &none()),
            None
        );
        assert_eq!(
            snapshot_command(false, None, Some("claude"), "", &none()),
            None
        );
        assert_eq!(
            snapshot_command(false, Some(" "), Some("claude"), "", &none()),
            None
        );
    }

    #[test]
    fn snapshot_honours_user_overrides_and_disables() {
        let mut u = none();
        u.insert("claude".into(), String::new());
        u.insert("codex".into(), "codex resume".into());
        assert_eq!(
            snapshot_command(false, Some("/p"), Some("claude"), "", &u),
            None
        );
        assert_eq!(
            snapshot_command(false, Some("/p"), Some("codex"), "", &u).as_deref(),
            Some("codex resume")
        );
    }

    #[test]
    fn only_commands_without_an_explicit_session_continue_latest() {
        for command in [
            "claude --continue",
            "claude -c",
            "codex resume --last",
            "opencode --continue",
            "pi --continue",
            "claude -c --model opus",
        ] {
            assert!(continues_latest(command), "{command}");
        }
        for command in [
            "claude --session 3f2a",
            "claude --continue --session-id 3f2a",
            "pi -s abc --continue",
            "codex resume 3f2a",
            "aider --restore-chat-history",
            "vim",
        ] {
            assert!(!continues_latest(command), "{command}");
        }
    }

    #[test]
    fn gate_lets_one_continue_latest_per_program_and_directory_run() {
        let mut gate = AutoRunGate::default();
        assert_eq!(
            gate.admit(run("claude --continue"), Some("/p")),
            run("claude --continue")
        );
        // Same agent, same directory: downgraded with the explanation.
        assert_eq!(
            gate.admit(run("claude --continue"), Some("/p")),
            Resume::Offer {
                command: "claude --continue".into(),
                note: Some(HELD_NOTE),
            }
        );
        // A user spelling of the same continue-latest flag collides too.
        assert!(matches!(
            gate.admit(run("claude -c"), Some("/p")),
            Resume::Offer { note: Some(_), .. }
        ));
    }

    #[test]
    fn gate_allows_different_directories_and_programs() {
        let mut gate = AutoRunGate::default();
        assert_eq!(
            gate.admit(run("claude --continue"), Some("/a")),
            run("claude --continue")
        );
        assert_eq!(
            gate.admit(run("claude --continue"), Some("/b")),
            run("claude --continue")
        );
        assert_eq!(
            gate.admit(run("codex resume --last"), Some("/a")),
            run("codex resume --last")
        );
    }

    #[test]
    fn gate_never_limits_explicit_sessions_or_non_runs() {
        let mut gate = AutoRunGate::default();
        assert_eq!(
            gate.admit(run("claude --session a1"), Some("/p")),
            run("claude --session a1")
        );
        assert_eq!(
            gate.admit(run("claude --session b2"), Some("/p")),
            run("claude --session b2")
        );
        assert_eq!(
            gate.admit(offer("claude --continue"), Some("/p")),
            offer("claude --continue")
        );
        assert_eq!(gate.admit(Resume::None, Some("/p")), Resume::None);
    }
}
