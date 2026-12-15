// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! UI-independent problem registry (ADR 0004).
//!
//! Every problem kind is registered once as a [`ProblemSpec`]. Raisers call
//! [`ProblemRegistry::raise`]; the registry decides the surface:
//!
//! * [`Disposition::Blocking`]: the problem is attached to its [`Subject`] and
//!   the subject renders the problem screen in place of its content.
//! * [`Disposition::Transient`]: the registry returns one notification draft;
//!   nothing is attached.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use labonair_notifications_core::{NotificationAction, NotificationDraft, NotificationKind};

/// Stable id of a problem kind, e.g. `"ssh.auth_failed"`.
pub type ProblemId = &'static str;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// The subject cannot continue: it shows the problem screen.
    Blocking,
    /// The subject still works: one notification, nothing attached.
    Transient,
}

/// What a problem is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subject {
    Pane(u64),
    Tab(u64),
    App,
}

/// A button on the problem screen or toast. `id` is handled by the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// The recommended action, rendered emphasised.
    pub primary: bool,
}

/// Static description of one problem kind.
#[derive(Debug, PartialEq, Eq)]
pub struct ProblemSpec {
    pub id: ProblemId,
    pub severity: Severity,
    pub disposition: Disposition,
    pub title: &'static str,
    /// Default detail when the raiser gives none.
    pub detail: &'static str,
    pub actions: &'static [ActionSpec],
    /// The screen offers the log accordion.
    pub has_log: bool,
}

/// A raised, still unresolved blocking problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveProblem {
    pub spec: &'static ProblemSpec,
    pub subject: Subject,
    /// Raiser-supplied detail (the raw error), if any.
    pub detail: Option<String>,
    seq: u64,
}

impl ActiveProblem {
    pub fn detail_text(&self) -> &str {
        self.detail.as_deref().unwrap_or(self.spec.detail)
    }
}

/// What `raise` decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Raised {
    /// Attached to its subject; the subject renders the screen.
    Screen,
    /// Publish this draft to the notification registry.
    Toast(NotificationDraft),
}

#[derive(Debug, Default)]
pub struct ProblemRegistry {
    specs: HashMap<ProblemId, &'static ProblemSpec>,
    active: Vec<ActiveProblem>,
    next_seq: u64,
}

impl ProblemRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a spec. Panics on a duplicate id: ids are a compile-time
    /// contract of the owner crates, not runtime data.
    pub fn register(&mut self, spec: &'static ProblemSpec) {
        let prev = self.specs.insert(spec.id, spec);
        assert!(prev.is_none(), "problem id registered twice: {}", spec.id);
    }

    pub fn register_all(&mut self, specs: &[&'static ProblemSpec]) {
        for spec in specs {
            self.register(spec);
        }
    }

    /// Raise a problem. `None` for an unregistered id (a programming error the
    /// caller may log).
    pub fn raise(
        &mut self,
        id: ProblemId,
        subject: Subject,
        detail: Option<String>,
    ) -> Option<Raised> {
        let spec = *self.specs.get(id)?;
        Some(match spec.disposition {
            Disposition::Blocking => {
                self.active
                    .retain(|p| !(p.subject == subject && p.spec.id == id));
                self.next_seq += 1;
                self.active.push(ActiveProblem {
                    spec,
                    subject,
                    detail,
                    seq: self.next_seq,
                });
                Raised::Screen
            }
            Disposition::Transient => Raised::Toast(toast(spec, &subject, detail)),
        })
    }

    /// Clear one problem once its cause is gone.
    pub fn resolve(&mut self, id: ProblemId, subject: &Subject) {
        self.active
            .retain(|p| !(p.spec.id == id && &p.subject == subject));
    }

    /// Clear every problem of a subject (pane or tab closed).
    pub fn resolve_subject(&mut self, subject: &Subject) {
        self.active.retain(|p| &p.subject != subject);
    }

    /// The problem a subject shows: highest severity, then most recent.
    pub fn blocking_for(&self, subject: &Subject) -> Option<&ActiveProblem> {
        self.active
            .iter()
            .filter(|p| &p.subject == subject)
            .max_by_key(|p| (p.spec.severity, p.seq))
    }
}

/// The process-wide registry. Owners declare `static` specs; a spec registers
/// itself on first use.
fn global() -> &'static Mutex<ProblemRegistry> {
    static G: OnceLock<Mutex<ProblemRegistry>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(ProblemRegistry::new()))
}

/// Make `spec` known to the global registry (idempotent).
pub fn register(spec: &'static ProblemSpec) {
    let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.specs.entry(spec.id).or_insert(spec);
}

/// Declare a transient problem spec (a toast without actions):
/// `transient!(PASTE_FAILED, "explorer.paste_failed", Error, "Paste failed", "Could not paste.");`
#[macro_export]
macro_rules! transient {
    ($name:ident, $id:literal, $sev:ident, $title:expr, $detail:expr) => {
        pub static $name: $crate::ProblemSpec = $crate::ProblemSpec {
            id: $id,
            severity: $crate::Severity::$sev,
            disposition: $crate::Disposition::Transient,
            title: $title,
            detail: $detail,
            actions: &[],
            has_log: false,
        };
    };
}

/// Raise `spec` on `subject` in the global registry.
pub fn raise(spec: &'static ProblemSpec, subject: Subject, detail: Option<String>) -> Raised {
    let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.specs.entry(spec.id).or_insert(spec);
    g.raise(spec.id, subject, detail).unwrap_or(Raised::Screen)
}

/// Clear `spec` on `subject` in the global registry.
pub fn resolve(spec: &'static ProblemSpec, subject: &Subject) {
    let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.resolve(spec.id, subject);
}

/// Clear every problem of `subject` (its pane or tab closed).
pub fn resolve_subject(subject: &Subject) {
    let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.resolve_subject(subject);
}

/// The blocking problem `subject` currently shows.
pub fn blocking_for(subject: &Subject) -> Option<ActiveProblem> {
    let g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.blocking_for(subject).cloned()
}

fn toast(
    spec: &'static ProblemSpec,
    subject: &Subject,
    detail: Option<String>,
) -> NotificationDraft {
    let kind = match spec.severity {
        Severity::Info => NotificationKind::Info,
        Severity::Warning => NotificationKind::Warning,
        Severity::Error => NotificationKind::Error,
    };
    let summary = detail.unwrap_or_else(|| spec.detail.to_string());
    let mut draft = NotificationDraft::new(kind, spec.title, summary)
        .dedupe_key(format!("{}:{subject:?}", spec.id));
    for a in spec.actions {
        draft = draft.action(NotificationAction::new(a.id, a.label));
    }
    draft
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETRY: ActionSpec = ActionSpec {
        id: "retry",
        label: "Retry",
        primary: true,
    };
    static LOST: ProblemSpec = ProblemSpec {
        id: "ssh.lost",
        severity: Severity::Error,
        disposition: Disposition::Blocking,
        title: "SSH connection lost",
        detail: "The connection ended.",
        actions: &[RETRY],
        has_log: true,
    };
    static HINT: ProblemSpec = ProblemSpec {
        id: "ssh.hint",
        severity: Severity::Warning,
        disposition: Disposition::Blocking,
        title: "Slow link",
        detail: "",
        actions: &[],
        has_log: false,
    };
    static PASTE: ProblemSpec = ProblemSpec {
        id: "explorer.paste",
        severity: Severity::Error,
        disposition: Disposition::Transient,
        title: "Paste failed",
        detail: "Could not paste.",
        actions: &[],
        has_log: false,
    };

    fn reg() -> ProblemRegistry {
        let mut r = ProblemRegistry::new();
        r.register_all(&[&LOST, &HINT, &PASTE]);
        r
    }

    #[test]
    fn blocking_attaches_and_resolves() {
        let mut r = reg();
        let s = Subject::Pane(1);
        assert_eq!(r.raise("ssh.lost", s.clone(), None), Some(Raised::Screen));
        assert_eq!(r.blocking_for(&s).unwrap().spec.id, "ssh.lost");
        assert!(r.blocking_for(&Subject::Pane(2)).is_none());
        r.resolve("ssh.lost", &s);
        assert!(r.blocking_for(&s).is_none());
    }

    #[test]
    fn highest_severity_wins_then_recency() {
        let mut r = reg();
        let s = Subject::Pane(1);
        r.raise("ssh.lost", s.clone(), Some("boom".into()));
        r.raise("ssh.hint", s.clone(), None);
        let p = r.blocking_for(&s).unwrap();
        assert_eq!(p.spec.id, "ssh.lost");
        assert_eq!(p.detail_text(), "boom");
    }

    #[test]
    fn transient_becomes_one_toast_and_attaches_nothing() {
        let mut r = reg();
        let Some(Raised::Toast(d)) = r.raise("explorer.paste", Subject::App, None) else {
            panic!("expected toast");
        };
        assert_eq!(d.title, "Paste failed");
        assert!(r.blocking_for(&Subject::App).is_none());
    }

    #[test]
    fn unknown_id_is_none() {
        assert!(reg().raise("nope", Subject::App, None).is_none());
    }
}
