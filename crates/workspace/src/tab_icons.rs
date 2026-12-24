// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The tab-icon registry: the single source of truth for which icon
//! a pane, tab, drag chip or tab list row shows.
//!
//! A [`TabIconRule`] says "when this matches, show this art". Rules are ranked
//! by [`IconTier`]: a coding agent beats a process / connection activity, which
//! beats the pane kind. Within one tier the rule registered **last** wins, so
//! general rules go first and a later contribution overrides a built-in.
//!
//! Adding an icon: add its glyph to `scripts/gen-tab-icons.py`, re-run it, and
//! add a rule in [`TabIconRegistry::builtin`] (or call
//! [`TabIconRegistry::register`] on the global from the owning module).

use std::sync::LazyLock;

use gpui::{App, BorrowAppContext as _, Global};
use labonair_terminal::agent::Agent;
use labonair_terminal::resume::normalize_process_name;
use labonair_ui_kit::TabIcon;

use crate::pane::PaneId;
use crate::pane_kind::PaneKind;
use crate::Workspace;

/// Priority class of a rule, lowest first.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum IconTier {
    /// What the pane is.
    Kind,
    /// What is going on in it: foreground program, connection, exit state.
    Activity,
    /// Which coding agent runs in it.
    Agent,
}

/// SSH connection behind a terminal pane.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SshLink {
    /// The session has ended.
    pub lost: bool,
    /// The host's picked icon key (`hosts.icon`).
    pub host_icon: Option<String>,
}

/// Everything a rule may look at.
#[derive(Clone, Debug)]
pub struct TabIconQuery {
    pub kind: PaneKind,
    pub agent: Option<Agent>,
    /// Foreground process, normalised; `None` for none or an interactive shell.
    pub process: Option<String>,
    pub ssh: Option<SshLink>,
    /// The local shell exited with a non-zero status.
    pub failed: bool,
}

fn pane_icon_order(active: Option<PaneId>, recency: &[PaneId], leaves: &[PaneId]) -> Vec<PaneId> {
    let mut order = Vec::with_capacity(leaves.len());
    if let Some(active) = active.filter(|pane| leaves.contains(pane)) {
        order.push(active);
    }
    for pane in recency.iter().chain(leaves) {
        if leaves.contains(pane) && !order.contains(pane) {
            order.push(*pane);
        }
    }
    order
}

fn open_pane_after(order: &mut Vec<PaneId>, active: PaneId, pane: PaneId) {
    order.retain(|existing| *existing != pane);
    let index = order
        .iter()
        .position(|existing| *existing == active)
        .map_or(0, |index| index + 1);
    order.insert(index, pane);
}

fn focus_pane(order: &mut Vec<PaneId>, pane: PaneId) {
    order.retain(|existing| *existing != pane);
    order.insert(0, pane);
}

impl Workspace {
    pub(crate) fn tab_pane_icon_order(&self, tab: u64, panes: &[PaneId]) -> Vec<PaneId> {
        let recency = self
            .pane_ui
            .icon_recency
            .get(&tab)
            .map(Vec::as_slice)
            .unwrap_or_default();
        pane_icon_order(Some(self.focused_pane(tab)), recency, panes)
    }

    pub(crate) fn record_pane_icon_focus(&mut self, tab: u64, pane: PaneId) {
        let panes = self.tab_pane_ids(tab);
        if !panes.contains(&pane) {
            return;
        }
        let mut order = self.tab_pane_icon_order(tab, &panes);
        focus_pane(&mut order, pane);
        self.pane_ui.icon_recency.insert(tab, order);
    }

    pub(crate) fn record_pane_icon_open(&mut self, tab: u64, pane: PaneId) {
        let panes = self.tab_pane_ids(tab);
        let active = self.focused_pane(tab);
        let mut order = self.tab_pane_icon_order(tab, &panes);
        if panes.contains(&pane) {
            open_pane_after(&mut order, active, pane);
            self.pane_ui.icon_recency.insert(tab, order);
        }
    }

    pub(crate) fn record_pane_icon_close(&mut self, tab: u64, pane: PaneId) {
        let panes = self.tab_pane_ids(tab);
        let mut order = self.tab_pane_icon_order(tab, &panes);
        order.retain(|existing| *existing != pane);
        self.pane_ui.icon_recency.insert(tab, order);
    }
}

impl TabIconQuery {
    pub fn new(kind: PaneKind) -> Self {
        Self {
            kind,
            agent: None,
            process: None,
            ssh: None,
            failed: false,
        }
    }

    /// Set the foreground process from its raw OS name.
    pub fn with_process(mut self, raw: &str) -> Self {
        let name = normalize_process_name(raw.trim_start_matches('-'));
        self.process = (!name.is_empty() && !is_shell(&name)).then_some(name);
        self
    }
}

/// Interactive shells are not an activity; their pane shows its kind icon.
fn is_shell(name: &str) -> bool {
    matches!(
        name,
        "zsh"
            | "bash"
            | "fish"
            | "sh"
            | "dash"
            | "nu"
            | "pwsh"
            | "elvish"
            | "xonsh"
            | "tcsh"
            | "csh"
            | "ksh"
    )
}

/// The condition of a rule.
#[derive(Clone, Copy, Debug)]
pub enum IconMatch {
    Kind(PaneKind),
    Agent(Agent),
    /// A foreground process with one of these normalised names.
    Process(&'static [&'static str]),
    /// Any foreground process other than a shell.
    AnyProcess,
    ShellFailed,
    /// An SSH pane; `host_icon: None` matches every host.
    Ssh {
        lost: bool,
        host_icon: Option<&'static str>,
    },
    /// Anything the variants above cannot express.
    When(fn(&TabIconQuery) -> bool),
}

impl IconMatch {
    fn matches(self, q: &TabIconQuery) -> bool {
        match self {
            Self::Kind(kind) => q.kind == kind,
            Self::Agent(agent) => q.agent == Some(agent),
            Self::Process(names) => q.process.as_deref().is_some_and(|p| names.contains(&p)),
            Self::AnyProcess => q.process.is_some(),
            Self::ShellFailed => q.failed,
            Self::Ssh { lost, host_icon } => q.ssh.as_ref().is_some_and(|link| {
                link.lost == lost && host_icon.is_none_or(|k| link.host_icon.as_deref() == Some(k))
            }),
            Self::When(test) => test(q),
        }
    }
}

/// What a matching rule shows.
#[derive(Clone, Copy, Debug)]
pub enum IconArt {
    One(TabIcon),
    /// A stable pick by process name, so a program keeps its colour.
    ByProcess(&'static [TabIcon]),
}

impl IconArt {
    fn pick(self, q: &TabIconQuery) -> TabIcon {
        match self {
            Self::One(icon) => icon,
            Self::ByProcess(icons) => {
                let name = q.process.as_deref().unwrap_or_default();
                let seed = name.bytes().fold(5381usize, |acc, b| {
                    acc.wrapping_mul(33).wrapping_add(b as usize)
                });
                icons[seed % icons.len()]
            }
        }
    }

    pub fn icons(&self) -> &[TabIcon] {
        match self {
            Self::One(icon) => std::slice::from_ref(icon),
            Self::ByProcess(icons) => icons,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TabIconRule {
    /// Unique, namespaced (`program.node`).
    pub id: &'static str,
    pub tier: IconTier,
    pub when: IconMatch,
    pub art: IconArt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabIconRuleError {
    DuplicateId(&'static str),
    NoArt(&'static str),
}

impl std::fmt::Display for TabIconRuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "tab icon rule `{id}` is already registered"),
            Self::NoArt(id) => write!(f, "tab icon rule `{id}` has no artwork"),
        }
    }
}

impl std::error::Error for TabIconRuleError {}

/// Shown only if no rule matches, which the built-in kind rules rule out.
const FALLBACK: TabIcon = TabIcon("tabs/terminal.svg");

macro_rules! art {
    ($name:literal) => {
        TabIcon(concat!("tabs/", $name, ".svg"))
    };
}

macro_rules! rule {
    ($id:expr, $tier:ident, $when:expr, $name:literal) => {
        TabIconRule {
            id: $id,
            tier: IconTier::$tier,
            when: $when,
            art: IconArt::One(art!($name)),
        }
    };
}

macro_rules! programs {
    ($($name:literal: [$($process:literal),+]),+ $(,)?) => {
        [$(rule!(
            concat!("program.", $name),
            Activity,
            IconMatch::Process(&[$($process),+]),
            $name
        )),+]
    };
}

/// The default SSH pair first, then one pair per pickable host icon.
macro_rules! ssh {
    ($($key:literal),+ $(,)?) => {
        [
            rule!(
                "ssh.default",
                Activity,
                IconMatch::Ssh { lost: false, host_icon: None },
                "ssh-server"
            ),
            rule!(
                "ssh.default.lost",
                Activity,
                IconMatch::Ssh { lost: true, host_icon: None },
                "ssh-server-lost"
            ),
            $(
                TabIconRule {
                    id: concat!("ssh.", $key),
                    tier: IconTier::Activity,
                    when: IconMatch::Ssh { lost: false, host_icon: Some($key) },
                    art: IconArt::One(TabIcon(concat!("tabs/ssh-", $key, ".svg"))),
                },
                TabIconRule {
                    id: concat!("ssh.", $key, ".lost"),
                    tier: IconTier::Activity,
                    when: IconMatch::Ssh { lost: true, host_icon: Some($key) },
                    art: IconArt::One(TabIcon(concat!("tabs/ssh-", $key, "-lost.svg"))),
                },
            )+
        ]
    };
}

#[derive(Clone, Debug, Default)]
pub struct TabIconRegistry {
    rules: Vec<TabIconRule>,
}

impl Global for TabIconRegistry {}

static BUILTIN: LazyLock<TabIconRegistry> = LazyLock::new(TabIconRegistry::builtin);

impl TabIconRegistry {
    fn register(&mut self, rule: TabIconRule) -> Result<(), TabIconRuleError> {
        if self.rules.iter().any(|r| r.id == rule.id) {
            return Err(TabIconRuleError::DuplicateId(rule.id));
        }
        if rule.art.icons().is_empty() {
            return Err(TabIconRuleError::NoArt(rule.id));
        }
        self.rules.push(rule);
        Ok(())
    }

    pub fn rules(&self) -> &[TabIconRule] {
        &self.rules
    }

    /// Highest tier first; within a tier the latest registration.
    pub fn resolve(&self, q: &TabIconQuery) -> TabIcon {
        [IconTier::Agent, IconTier::Activity, IconTier::Kind]
            .into_iter()
            .find_map(|tier| {
                self.rules
                    .iter()
                    .rev()
                    .find(|r| r.tier == tier && r.when.matches(q))
            })
            .map_or(FALLBACK, |r| r.art.pick(q))
    }

    /// The application's registry: the built-ins until a contribution created
    /// the global.
    pub fn read(cx: &App) -> &Self {
        cx.try_global::<Self>().unwrap_or(&BUILTIN)
    }

    /// Contribute a rule from an owning module.
    pub fn contribute(cx: &mut App, rule: TabIconRule) -> Result<(), TabIconRuleError> {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::builtin());
        }
        cx.update_global::<Self, _>(|registry, _| registry.register(rule))
    }

    pub fn builtin() -> Self {
        let mut registry = Self::default();
        for rule in builtin_rules() {
            // Duplicate built-in ids are caught by `builtin_rules_are_unique`.
            let _ = registry.register(rule);
        }
        registry
    }
}

fn builtin_rules() -> Vec<TabIconRule> {
    use IconMatch::{Agent as A, Kind as K};
    let mut rules = vec![
        rule!("kind.terminal", Kind, K(PaneKind::Terminal), "terminal"),
        rule!("kind.editor", Kind, K(PaneKind::Editor), "editor"),
        rule!("kind.sftp", Kind, K(PaneKind::Sftp), "sftp"),
        rule!("kind.git-graph", Kind, K(PaneKind::GitGraph), "git-graph"),
        rule!("kind.diff", Kind, K(PaneKind::Diff), "diff"),
        rule!(
            "kind.onboarding",
            Kind,
            K(PaneKind::Onboarding),
            "onboarding"
        ),
        rule!(
            "terminal.failed",
            Activity,
            IconMatch::ShellFailed,
            "terminal-failed"
        ),
        // The catch-all for programs comes before the named ones.
        TabIconRule {
            id: "program.unknown",
            tier: IconTier::Activity,
            when: IconMatch::AnyProcess,
            art: IconArt::ByProcess(&[
                art!("program-0"),
                art!("program-1"),
                art!("program-2"),
                art!("program-3"),
                art!("program-4"),
                art!("program-5"),
            ]),
        },
    ];
    rules.extend(programs![
        "node": ["node"],
        "deno": ["deno"],
        "bun": ["bun"],
        "python": ["python", "python3", "ipython"],
        "go": ["go"],
        "rust": ["cargo", "rustc"],
        "ruby": ["ruby", "irb"],
        "lua": ["lua"],
        "php": ["php"],
        "swift": ["swift"],
        "kotlin": ["kotlin"],
        "npm": ["npm"],
        "pnpm": ["pnpm"],
        "yarn": ["yarn"],
        "vite": ["vite"],
        "tests": ["pytest"],
        "git": ["git", "tig"],
        "lazygit": ["lazygit"],
        "github": ["gh"],
        "vim": ["vim", "vi", "view"],
        "neovim": ["nvim"],
        "helix": ["hx"],
        "emacs": ["emacs"],
        "text-editor": ["nano", "micro"],
        "gui-editor": ["zed", "code"],
        "monitor": ["top", "htop", "btop"],
        "remote-shell": ["ssh", "mosh"],
        "network": ["nc", "telnet"],
        "ping": ["ping"],
        "download": ["curl", "wget"],
        "transfer": ["scp", "sftp", "rsync"],
        "docker": ["docker", "lazydocker"],
        "kubernetes": ["kubectl", "k9s"],
        "terraform": ["terraform", "tofu"],
        "cloud-cli": ["aws", "gcloud", "az"],
        "postgres": ["psql"],
        "mysql": ["mysql"],
        "redis": ["redis-cli"],
        "sqlite": ["sqlite3"],
        "tmux": ["tmux"],
        "build": ["make", "cmake", "gradle", "gradlew", "mvn"],
        "pager": ["less", "man"],
        "files": ["ranger", "yazi", "mc", "nnn"],
        "fuzzy": ["fzf"],
        "watch": ["watch"],
        "logs": ["tail"],
        "ai-cli": ["aider", "gemini"],
        "local-model": ["ollama"],
    ]);
    // One entry per `hosts.icon` key; SSH outranks the failed-shell rule.
    rules.extend(ssh![
        "server",
        "laptop",
        "monitor",
        "mac-studio",
        "terminal",
        "globe",
        "shield",
        "zap",
        "home",
        "git",
        "cloud",
    ]);
    rules.extend([
        rule!("agent.claude", Agent, A(Agent::ClaudeCode), "agent-claude"),
        rule!("agent.codex", Agent, A(Agent::Codex), "agent-codex"),
        rule!("agent.pi", Agent, A(Agent::Pi), "agent-pi"),
        rule!(
            "agent.opencode",
            Agent,
            A(Agent::OpenCode),
            "agent-opencode"
        ),
    ]);
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(q: &TabIconQuery) -> &'static str {
        TabIconRegistry::builtin().resolve(q).path()
    }

    #[test]
    fn builtin_rules_are_unique() {
        assert_eq!(
            builtin_rules().len(),
            TabIconRegistry::builtin().rules().len()
        );
    }

    #[test]
    fn every_kind_has_its_own_icon() {
        let mut seen = std::collections::HashSet::new();
        for kind in PaneKind::ALL {
            assert!(seen.insert(icon(&TabIconQuery::new(kind))), "{kind:?}");
        }
    }

    #[test]
    fn agent_beats_activity_beats_kind() {
        let mut q = TabIconQuery::new(PaneKind::Terminal);
        assert_eq!(icon(&q), "tabs/terminal.svg");
        q = q.with_process("/usr/local/bin/node");
        assert_eq!(icon(&q), "tabs/node.svg");
        q.agent = Some(Agent::ClaudeCode);
        assert_eq!(icon(&q), "tabs/agent-claude.svg");
    }

    #[test]
    fn every_supported_agent_has_its_own_icon() {
        for (agent, expected) in [
            (Agent::ClaudeCode, "tabs/agent-claude.svg"),
            (Agent::Codex, "tabs/agent-codex.svg"),
            (Agent::Pi, "tabs/agent-pi.svg"),
            (Agent::OpenCode, "tabs/agent-opencode.svg"),
        ] {
            let mut query = TabIconQuery::new(PaneKind::Terminal);
            query.agent = Some(agent);
            assert_eq!(icon(&query), expected, "{agent:?}");
        }
    }

    #[test]
    fn shells_are_no_activity_and_unknown_programs_are_stable() {
        let q = |p| TabIconQuery::new(PaneKind::Terminal).with_process(p);
        assert_eq!(icon(&q("-zsh")), "tabs/terminal.svg");
        assert_eq!(icon(&q("")), "tabs/terminal.svg");
        assert!(icon(&q("frobnicate")).starts_with("tabs/program-"));
        assert_eq!(icon(&q("frobnicate")), icon(&q("frobnicate")));
    }

    #[test]
    fn ssh_uses_the_host_icon_and_marks_a_lost_session() {
        let mut q = TabIconQuery::new(PaneKind::Terminal);
        q.ssh = Some(SshLink::default());
        assert_eq!(icon(&q), "tabs/ssh-server.svg");
        q.ssh = Some(SshLink {
            lost: true,
            host_icon: Some("zap".into()),
        });
        assert_eq!(icon(&q), "tabs/ssh-zap-lost.svg");
        q.ssh = Some(SshLink {
            lost: false,
            host_icon: Some("not-a-key".into()),
        });
        assert_eq!(icon(&q), "tabs/ssh-server.svg");
    }

    #[test]
    fn later_rules_override_and_duplicates_are_rejected() {
        let mut registry = TabIconRegistry::builtin();
        let own = rule!(
            "test.node",
            Activity,
            IconMatch::When(|q| q.process.as_deref() == Some("node")),
            "vite"
        );
        registry.register(own).unwrap();
        assert_eq!(
            registry.register(own),
            Err(TabIconRuleError::DuplicateId("test.node"))
        );
        let q = TabIconQuery::new(PaneKind::Terminal).with_process("node");
        assert_eq!(registry.resolve(&q).path(), "tabs/vite.svg");
    }

    #[test]
    fn pane_icon_order_uses_focus_then_mru_before_visual_order() {
        assert_eq!(
            pane_icon_order(Some(3), &[3, 1, 2], &[1, 2, 3, 4]),
            [3, 1, 2, 4]
        );
    }

    #[test]
    fn opening_and_focusing_panes_updates_the_mru_order() {
        let mut order = vec![1, 2];
        open_pane_after(&mut order, 1, 3);
        assert_eq!(order, [1, 3, 2]);

        focus_pane(&mut order, 2);
        assert_eq!(order, [2, 1, 3]);
    }

    #[test]
    fn pane_icon_order_prunes_closed_panes_and_duplicates() {
        assert_eq!(
            pane_icon_order(Some(2), &[2, 1, 1, 8], &[1, 2, 3]),
            [2, 1, 3]
        );
    }
}
