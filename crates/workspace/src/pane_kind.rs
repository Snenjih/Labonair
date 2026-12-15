// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane kinds and their display metadata (ADR 0002).
//!
//! A tab is a pane group and each leaf of its tree is a pane of some
//! [`PaneKind`]; a tab carries the kind of the pane it was opened for. This
//! module is deliberately free of GPUI entities. It only carries the static
//! per-kind facts (label, singleton / split policy) and the display metadata
//! the pane bar and the tab label need. The live views are owned by the
//! adapters under `workspace/src/pane_items/`.

/// What a pane hosts, and what a tab was opened as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PaneKind {
    /// A local or SSH terminal.
    Terminal,
    /// A code editor.
    Editor,
    /// An SFTP file browser.
    Sftp,
    /// A commit-graph view.
    GitGraph,
    /// Working-tree changes or a read-only committed change.
    Diff,
    /// The first-run onboarding page, hosted from a view the shell supplies.
    Onboarding,
}

impl PaneKind {
    /// Every kind, in a stable order (tests, menus).
    pub const ALL: [PaneKind; 6] = [
        PaneKind::Terminal,
        PaneKind::Editor,
        PaneKind::Sftp,
        PaneKind::GitGraph,
        PaneKind::Diff,
        PaneKind::Onboarding,
    ];

    /// Plural label for "Close All {kind}" menu entries.
    pub fn plural_label(self) -> &'static str {
        match self {
            PaneKind::Terminal => "Terminals",
            PaneKind::Editor => "Editors",
            PaneKind::Sftp => "SFTP Tabs",
            PaneKind::GitGraph => "Git Graphs",
            PaneKind::Diff => "Diffs",
            PaneKind::Onboarding => "Onboarding",
        }
    }

    /// The default title used before anything more specific is known.
    pub fn default_title(self) -> &'static str {
        match self {
            PaneKind::Terminal => "Terminal",
            PaneKind::Editor => "Untitled",
            PaneKind::Sftp => "SFTP",
            PaneKind::GitGraph => "Git Graph",
            PaneKind::Diff => "Diff",
            PaneKind::Onboarding => "Onboarding",
        }
    }

    /// Default human label, used until the adapter reports a more specific
    /// title.
    pub fn label(self) -> &'static str {
        self.default_title()
    }

    /// Singleton kinds exist at most once per workspace: opening one again
    /// focuses the existing pane instead of creating a duplicate. They can
    /// still be moved between groups and tabs.
    pub fn is_singleton(self) -> bool {
        matches!(
            self,
            PaneKind::GitGraph | PaneKind::Diff | PaneKind::Onboarding
        )
    }

    /// Whether `pane::SplitRight/Down` may clone this pane. Singletons cannot
    /// (the button is disabled with a tooltip).
    pub fn can_split(self) -> bool {
        !self.is_singleton()
    }
}

/// Display metadata of one pane, as reported by its adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneMeta {
    pub kind: PaneKind,
    /// Adapter-supplied title; empty means "use the kind's default label".
    pub title: String,
    /// Unsaved changes (editor panes); drives the per-pane close confirmation.
    pub dirty: bool,
}

impl PaneMeta {
    /// Metadata with an empty title and `dirty == false`.
    pub fn new(kind: PaneKind) -> Self {
        Self {
            kind,
            title: String::new(),
            dirty: false,
        }
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn with_dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// The title to render: the adapter title, else the kind label.
    pub fn display_title(&self) -> &str {
        if self.title.is_empty() {
            self.kind.label()
        } else {
            &self.title
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singleton_and_split_policy() {
        for k in [PaneKind::GitGraph, PaneKind::Diff, PaneKind::Onboarding] {
            assert!(k.is_singleton(), "{k:?}");
            assert!(!k.can_split(), "{k:?}");
        }
        for k in [PaneKind::Terminal, PaneKind::Editor, PaneKind::Sftp] {
            assert!(!k.is_singleton(), "{k:?}");
            assert!(k.can_split(), "{k:?}");
        }
    }

    #[test]
    fn display_title_falls_back_to_kind_label() {
        let m = PaneMeta::new(PaneKind::Terminal);
        assert_eq!(m.display_title(), "Terminal");
        assert_eq!(m.clone().with_title("build").display_title(), "build");
        assert!(!m.dirty);
        assert!(m.with_dirty(true).dirty);
    }
}
