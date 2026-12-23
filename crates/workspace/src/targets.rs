// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Target resolution for commands: which Space, tab or pane a
//! [`CommandTarget`] names, and the SSH host behind it. The dispatcher asks
//! [`WorkspaceTargets`] before a handler runs, so handlers receive ids and
//! never guess "the active one" themselves.

use gpui::{App, Entity, WeakEntity};
use labonair_commands::TargetResolver;
use labonair_commands_core::{CommandError, CommandTarget, HostReach, ResolvedTarget, Scope};

use crate::command_exec::{pane_public, space_public, tab_public};
use crate::pane::PaneId;
use crate::spaces::SpaceId;
use crate::Workspace;

/// The [`TargetResolver`] of the main window's workspace.
pub struct WorkspaceTargets {
    workspace: WeakEntity<Workspace>,
}

impl WorkspaceTargets {
    pub fn new(workspace: &Entity<Workspace>) -> Self {
        Self {
            workspace: workspace.downgrade(),
        }
    }
}

impl TargetResolver for WorkspaceTargets {
    fn resolve(
        &self,
        scope: Scope,
        target: &CommandTarget,
        required: bool,
        host_reach: HostReach,
        cx: &App,
    ) -> Result<ResolvedTarget, CommandError> {
        let workspace = self
            .workspace
            .upgrade()
            .ok_or_else(|| CommandError::unavailable("the workspace is closed"))?;
        workspace
            .read(cx)
            .resolve_target(scope, target, required, host_reach, cx)
    }
}

/// One pane as seen by target resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneCandidate {
    /// `space:<uuid>` of the pane's tab.
    pub space: String,
    /// `tab:<uuid>`.
    pub tab: String,
    pub tab_key: u64,
    pub pane: PaneId,
    /// `pane:<uuid>`.
    pub id: Option<String>,
    pub label: Option<String>,
    /// The focused pane of its tab.
    pub focused: bool,
}

/// One tab as seen by target resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabCandidate {
    /// `space:<uuid>` of the tab's Space.
    pub space: String,
    /// `tab:<uuid>`.
    pub id: String,
    pub key: u64,
    pub label: String,
}

/// The items `selector` names: exact public id, label (both ignoring case),
/// 1-based position, then an id suffix of at least four characters. The first
/// rule with a match decides.
fn select<'a, T>(
    items: &[&'a T],
    selector: &str,
    id: impl Fn(&T) -> Option<&str>,
    label: impl Fn(&T) -> Option<&str>,
) -> Vec<&'a T> {
    let matching = |name: &dyn Fn(&T) -> Option<&str>| -> Vec<&'a T> {
        items
            .iter()
            .copied()
            .filter(|item| name(item).is_some_and(|v| v.eq_ignore_ascii_case(selector)))
            .collect()
    };
    let by_id = matching(&id);
    if !by_id.is_empty() {
        return by_id;
    }
    let by_label = matching(&label);
    if !by_label.is_empty() {
        return by_label;
    }
    if let Ok(position) = selector.parse::<usize>() {
        return position
            .checked_sub(1)
            .and_then(|index| items.get(index).copied())
            .into_iter()
            .collect();
    }
    if selector.len() < 4 {
        return Vec::new();
    }
    let selector = selector.to_ascii_lowercase();
    items
        .iter()
        .copied()
        .filter(|item| {
            id(item).is_some_and(|id| {
                id.rsplit_once(':')
                    .map_or(id, |(_, suffix)| suffix)
                    .to_ascii_lowercase()
                    .ends_with(&selector)
            })
        })
        .collect()
}

fn one<'a, T>(
    matches: Vec<&'a T>,
    noun: &str,
    describe: impl Fn(&T) -> String,
) -> Result<&'a T, CommandError> {
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(CommandError::no_target(format!(
            "no {noun} matches the target"
        ))),
        _ => Err(CommandError::ambiguous_target(format!(
            "target matches several {noun}s: {}",
            matches
                .iter()
                .map(|item| describe(item))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// The tab `selector` names within `space` (all Spaces when `None`).
pub(crate) fn resolve_tab<'a>(
    tabs: &'a [TabCandidate],
    space: Option<&str>,
    selector: &str,
) -> Result<&'a TabCandidate, CommandError> {
    let scoped: Vec<&TabCandidate> = tabs
        .iter()
        .filter(|tab| space.is_none_or(|space| space == tab.space))
        .collect();
    one(
        select(
            &scoped,
            selector,
            |tab| Some(tab.id.as_str()),
            |tab| Some(tab.label.as_str()),
        ),
        "tab",
        |tab| tab.id.clone(),
    )
}

/// The pane a non-space-only `target` names. An empty target is the focused
/// pane of `active_tab`; a space alone only resolves for the active tab.
pub(crate) fn resolve_pane<'a>(
    panes: &'a [PaneCandidate],
    target: &CommandTarget,
    active_tab: Option<u64>,
) -> Result<&'a PaneCandidate, CommandError> {
    let scoped: Vec<&PaneCandidate> = panes
        .iter()
        .filter(|c| {
            target.space.as_ref().is_none_or(|s| *s == c.space)
                && target.tab.as_ref().is_none_or(|t| *t == c.tab)
        })
        .collect();
    let matches = match &target.pane {
        Some(pane) => select(&scoped, pane, |c| c.id.as_deref(), |c| c.label.as_deref()),
        None => scoped
            .into_iter()
            .filter(|c| c.focused && (target.tab.is_some() || Some(c.tab_key) == active_tab))
            .collect(),
    };
    one(matches, "pane", |c| {
        c.id.as_deref()
            .or(c.label.as_deref())
            .unwrap_or("unknown")
            .to_owned()
    })
}

impl Workspace {
    /// The public ids and SSH hosts of what `target` names for a command of
    /// `scope`. A Space scope reaches no host by default; `SpaceContents` includes
    /// hosts behind every pane in the space. A tab scope reaches the hosts behind
    /// every pane of the tab; the pane scopes reach the host behind the resolved
    /// pane.
    pub(crate) fn resolve_target(
        &self,
        scope: Scope,
        target: &CommandTarget,
        required: bool,
        host_reach: HostReach,
        cx: &App,
    ) -> Result<ResolvedTarget, CommandError> {
        if required && target.is_empty() {
            return Err(CommandError::no_target("the command needs a target"));
        }
        let mut resolved = match scope {
            Scope::App | Scope::Window => Ok(ResolvedTarget::default()),
            Scope::Space => {
                let space = self.target_space(target, cx)?;
                Ok(ResolvedTarget {
                    space: self.space_id_of(space, cx),
                    ..ResolvedTarget::default()
                })
            }
            Scope::Tab => {
                let tab = self.target_tab(target, cx)?;
                let mut hosts: Vec<String> = self
                    .tab_pane_ids(tab)
                    .into_iter()
                    .filter_map(|pane| self.host_behind_pane(pane, cx))
                    .collect();
                hosts.sort();
                hosts.dedup();
                Ok(ResolvedTarget {
                    space: self.space_id_of_tab(tab, cx),
                    tab: self.tab_id_of(tab, cx),
                    hosts,
                    ..ResolvedTarget::default()
                })
            }
            Scope::Pane | Scope::Terminal | Scope::Editor => {
                let (tab, pane) = match scope {
                    Scope::Terminal => self.target_terminal_pane(target, cx)?,
                    Scope::Editor => self.target_editor_pane(target, cx)?,
                    _ => self.target_pane(target, cx)?,
                };
                let id = self
                    .panes
                    .record(pane)
                    .map(|record| pane_public(record.public_id))
                    .ok_or_else(|| CommandError::unavailable("the pane is not ready yet"))?;
                Ok(ResolvedTarget {
                    space: self.space_id_of_tab(tab, cx),
                    tab: self.tab_id_of(tab, cx),
                    pane: Some(id),
                    hosts: self.host_behind_pane(pane, cx).into_iter().collect(),
                })
            }
        }?;
        match host_reach {
            HostReach::Target => {}
            HostReach::PaneSiblings => {
                let (tab, keep) = self.target_pane(target, cx)?;
                resolved.hosts = self
                    .tab_pane_ids(tab)
                    .into_iter()
                    .filter(|pane| *pane != keep)
                    .filter_map(|pane| self.host_behind_pane(pane, cx))
                    .collect();
            }
            HostReach::TabSiblings => {
                let keep = self.target_tab(target, cx)?;
                let space = self
                    .tabs
                    .read(cx)
                    .get(keep)
                    .map(|tab| tab.space_id)
                    .ok_or_else(|| CommandError::unavailable("the tab is gone"))?;
                resolved.hosts = self
                    .tabs
                    .read(cx)
                    .tabs_in_space(space)
                    .into_iter()
                    .filter(|tab| tab.id != keep)
                    .flat_map(|tab| self.tab_pane_ids(tab.id))
                    .filter_map(|pane| self.host_behind_pane(pane, cx))
                    .collect();
            }
            HostReach::SpaceContents => {
                let space = self.target_space(target, cx)?;
                resolved.hosts = self
                    .tabs
                    .read(cx)
                    .tabs_in_space(space)
                    .into_iter()
                    .flat_map(|tab| self.tab_pane_ids(tab.id))
                    .filter_map(|pane| self.host_behind_pane(pane, cx))
                    .collect();
            }
        }
        resolved.hosts.sort();
        resolved.hosts.dedup();
        Ok(resolved)
    }

    /// The SSH host behind a terminal, SFTP browser or remote-file editor.
    pub(crate) fn host_behind_pane(&self, pane: PaneId, cx: &App) -> Option<String> {
        if let Some(host) = self.pane_ssh_host(pane) {
            return Some(host);
        }
        if let Some(sftp) = self.panes.sftp(pane) {
            return Some(sftp.view.read(cx).host_id().to_string());
        }
        let slot = self.editor_slot_of_pane(pane)?;
        self.remote_edits.read(cx).host_of(slot).map(str::to_owned)
    }

    pub(crate) fn space_id_of(&self, space: SpaceId, cx: &App) -> Option<String> {
        self.shared
            .ready
            .then(|| self.spaces.read(cx).get(space))
            .flatten()
            .map(|space| space_public(space.shared_id))
    }

    fn space_id_of_tab(&self, tab: u64, cx: &App) -> Option<String> {
        let space = self.tabs.read(cx).get(tab)?.space_id;
        self.space_id_of(space, cx)
    }

    fn tab_id_of(&self, tab: u64, cx: &App) -> Option<String> {
        self.tabs.read(cx).get(tab).map(|t| tab_public(t.shared_id))
    }

    /// `space:` targets need shared storage, and only the Space this window
    /// has open can be named.
    pub(crate) fn check_space_target(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<(), CommandError> {
        let Some(wanted) = &target.space else {
            return Ok(());
        };
        if !self.shared.ready {
            return Err(CommandError::unavailable(
                "Spaces have no public ids while shared storage is unavailable",
            ));
        }
        let spaces = self.spaces.read(cx);
        let Some(space) = spaces
            .spaces()
            .iter()
            .find(|s| space_public(s.shared_id) == *wanted)
        else {
            return Err(CommandError::no_target("no such Space"));
        };
        if space.id != spaces.active_id() {
            return Err(CommandError::unavailable(
                "that Space is not open in this window",
            ));
        }
        Ok(())
    }

    /// The Space `target` names, else the active one. A tab or pane in the
    /// target only names its Space, which must be the open one.
    pub(crate) fn target_space(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<SpaceId, CommandError> {
        self.check_space_target(target, cx)?;
        let active = self.spaces.read(cx).active_id();
        if target.tab.is_some() || target.pane.is_some() {
            let (tab, _) = self.target_pane(target, cx)?;
            let space = self.tabs.read(cx).get(tab).map(|tab| tab.space_id);
            if space != Some(active) {
                return Err(CommandError::unavailable(
                    "that Space is not open in this window",
                ));
            }
        }
        Ok(active)
    }

    fn tab_candidates(&self, cx: &App) -> Vec<TabCandidate> {
        let spaces = self.spaces.read(cx);
        self.tabs
            .read(cx)
            .tabs()
            .iter()
            .filter_map(|tab| {
                let space = spaces.get(tab.space_id)?;
                Some(TabCandidate {
                    space: space_public(space.shared_id),
                    id: tab_public(tab.shared_id),
                    key: tab.id,
                    label: tab.label().to_owned(),
                })
            })
            .collect()
    }

    pub(crate) fn pane_candidates(&self, cx: &App) -> Vec<PaneCandidate> {
        let spaces = self.spaces.read(cx);
        let mut candidates = Vec::new();
        for tab in self.tabs.read(cx).tabs() {
            let Some(space) = spaces.get(tab.space_id) else {
                continue;
            };
            let focused = self.focused_pane(tab.id);
            for pane in self.tab_pane_ids(tab.id) {
                candidates.push(PaneCandidate {
                    space: space_public(space.shared_id),
                    tab: tab_public(tab.shared_id),
                    tab_key: tab.id,
                    pane,
                    id: self.panes.record(pane).map(|r| pane_public(r.public_id)),
                    label: self.panes.record(pane).and_then(|r| r.label.clone()),
                    focused: pane == focused,
                });
            }
        }
        candidates
    }

    /// `target` with its tab selector replaced by the tab's public id.
    fn with_resolved_tab(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<CommandTarget, CommandError> {
        let mut target = target.clone();
        if let Some(selector) = &target.tab {
            let tabs = self.tab_candidates(cx);
            target.tab = Some(
                resolve_tab(&tabs, target.space.as_deref(), selector)?
                    .id
                    .clone(),
            );
        }
        Ok(target)
    }

    /// `(tab, pane)` named by `target`, or the focused pane of the active tab.
    pub(crate) fn target_pane(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<(u64, PaneId), CommandError> {
        self.check_space_target(target, cx)?;
        let target = self.with_resolved_tab(target, cx)?;
        let active = self.active_pane(cx).map(|(tab, _)| tab);
        let candidates = self.pane_candidates(cx);
        resolve_pane(&candidates, &target, active).map(|c| (c.tab_key, c.pane))
    }

    /// `(tab, pane)` of the pane with exactly this public id, as resolved
    /// for a command's `call.target`.
    pub(crate) fn pane_with_public_id(
        &self,
        id: &str,
        cx: &App,
    ) -> Result<(u64, PaneId), CommandError> {
        self.pane_candidates(cx)
            .into_iter()
            .find(|candidate| candidate.id.as_deref() == Some(id))
            .map(|candidate| (candidate.tab_key, candidate.pane))
            .ok_or_else(|| CommandError::unavailable("the pane is gone"))
    }

    /// The tab `target` names (through its tab or pane), else the active tab.
    pub(crate) fn target_tab(&self, target: &CommandTarget, cx: &App) -> Result<u64, CommandError> {
        self.check_space_target(target, cx)?;
        if target.tab.is_none() && target.pane.is_none() && target.space.is_none() {
            return self
                .active_pane(cx)
                .map(|(tab, _)| tab)
                .ok_or_else(|| CommandError::no_target("no active tab"));
        }
        self.target_pane(target, cx).map(|(tab, _)| tab)
    }

    fn target_terminal_pane(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<(u64, PaneId), CommandError> {
        let (tab, pane) = self.target_pane(target, cx)?;
        if self.panes.terminal(pane).is_none() {
            return Err(CommandError::unavailable("the pane is not a terminal"));
        }
        Ok((tab, pane))
    }

    /// The editor pane `target` names. Without a pane target: the focused
    /// pane of the target (else active) tab when it is an editor, otherwise
    /// another editor of that tab.
    fn target_editor_pane(
        &self,
        target: &CommandTarget,
        cx: &App,
    ) -> Result<(u64, PaneId), CommandError> {
        let is_editor = |pane: PaneId| self.editor_slot_of_pane(pane).is_some();
        if target.pane.is_some() {
            let (tab, pane) = self.target_pane(target, cx)?;
            return if is_editor(pane) {
                Ok((tab, pane))
            } else {
                Err(CommandError::unavailable("the pane is not an editor"))
            };
        }
        let (tab, focused) = self.target_pane(target, cx)?;
        if is_editor(focused) {
            return Ok((tab, focused));
        }
        self.tab_pane_ids(tab)
            .into_iter()
            .find(|pane| is_editor(*pane))
            .map(|pane| (tab, pane))
            .ok_or_else(|| {
                CommandError::no_target(if target.tab.is_some() {
                    "no editor in the tab"
                } else {
                    "no editor in the active tab"
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::CommandErrorCode;

    use super::*;
    use crate::pane::SplitDirection;
    use crate::test_fixture::Fixture;

    fn candidate(tab_key: u64, pane: PaneId, label: &str, focused: bool) -> PaneCandidate {
        PaneCandidate {
            space: "space:a".into(),
            tab: format!("tab:{tab_key}"),
            tab_key,
            pane,
            id: Some(format!("pane:{pane}")),
            label: (!label.is_empty()).then(|| label.to_string()),
            focused,
        }
    }

    fn target(tab: Option<&str>, pane: Option<&str>) -> CommandTarget {
        CommandTarget {
            space: None,
            tab: tab.map(str::to_string),
            pane: pane.map(str::to_string),
        }
    }

    fn panes() -> [PaneCandidate; 3] {
        [
            candidate(1, 10, "build", true),
            candidate(1, 11, "logs", false),
            candidate(2, 20, "logs", true),
        ]
    }

    fn pane_of(t: CommandTarget) -> Result<PaneId, CommandError> {
        resolve_pane(&panes(), &t, Some(1)).map(|c| c.pane)
    }

    #[test]
    fn resolves_a_pane_by_public_id() {
        assert_eq!(pane_of(target(None, Some("pane:11"))), Ok(11));
        assert_eq!(pane_of(target(None, Some("PANE:11"))), Ok(11));
        assert_eq!(pane_of(CommandTarget::default()), Ok(10));
        assert_eq!(pane_of(target(Some("tab:2"), None)), Ok(20));
    }

    #[test]
    fn resolves_a_pane_by_label_ignoring_case() {
        assert_eq!(pane_of(target(None, Some("build"))), Ok(10));
        assert_eq!(pane_of(target(None, Some("BUILD"))), Ok(10));
        assert_eq!(pane_of(target(Some("tab:2"), Some("logs"))), Ok(20));
    }

    #[test]
    fn resolves_a_pane_by_position() {
        assert_eq!(pane_of(target(Some("tab:1"), Some("2"))), Ok(11));
        assert_eq!(pane_of(target(None, Some("3"))), Ok(20));
        assert_eq!(
            pane_of(target(None, Some("0"))).unwrap_err().code,
            CommandErrorCode::NoTarget
        );
    }

    #[test]
    fn resolves_a_pane_by_id_suffix() {
        let mut first = candidate(1, 10, "first", true);
        first.id = Some("pane:0000dead".into());
        let mut second = candidate(1, 20, "second", false);
        second.id = Some("pane:1111beef".into());
        let panes = [first, second];
        let named = |pane: &str| target(None, Some(pane));
        assert_eq!(
            resolve_pane(&panes, &named("dead"), Some(1)).unwrap().pane,
            10
        );
        assert_eq!(
            resolve_pane(&panes, &named("0000DEAD"), Some(1))
                .unwrap()
                .pane,
            10
        );
        assert_eq!(
            resolve_pane(&panes, &named("ead"), Some(1))
                .unwrap_err()
                .code,
            CommandErrorCode::NoTarget,
            "a suffix shorter than four characters is not accepted"
        );
    }

    #[test]
    fn ambiguous_label_is_ambiguous_target() {
        assert_eq!(
            pane_of(target(None, Some("logs"))).unwrap_err().code,
            CommandErrorCode::AmbiguousTarget
        );
    }

    #[test]
    fn ambiguous_tab_error_does_not_expose_tab_labels() {
        let tabs = [
            TabCandidate {
                space: "space:1".into(),
                id: "tab:1".into(),
                key: 1,
                label: "private-process-title".into(),
            },
            TabCandidate {
                space: "space:1".into(),
                id: "tab:2".into(),
                key: 2,
                label: "private-process-title".into(),
            },
        ];
        let error = resolve_tab(&tabs, None, "private-process-title").unwrap_err();
        assert_eq!(error.code, CommandErrorCode::AmbiguousTarget);
        assert!(!error.message.contains("private-process-title"));
        assert!(error.message.contains("tab:1"));
        assert!(error.message.contains("tab:2"));
    }

    #[test]
    fn unknown_pane_is_no_target() {
        assert_eq!(
            pane_of(target(None, Some("pane:99"))).unwrap_err().code,
            CommandErrorCode::NoTarget
        );
        assert_eq!(
            pane_of(target(Some("tab:9"), None)).unwrap_err().code,
            CommandErrorCode::NoTarget
        );
        assert_eq!(
            pane_of(target(Some("tab:2"), Some("pane:11")))
                .unwrap_err()
                .code,
            CommandErrorCode::NoTarget,
            "a pane outside the named tab"
        );
    }

    fn open_terminal(fixture: &Fixture, cx: &mut gpui::VisualTestContext) {
        fixture
            .workspace
            .update_in(cx, |ws, window, cx| ws.new_terminal_tab(window, cx));
        fixture.wait(cx, "the terminal tab", |ws, _| {
            ws.panes.terminals().count() == 1
        });
    }

    fn resolve(
        fixture: &Fixture,
        cx: &mut gpui::VisualTestContext,
        scope: Scope,
        target: &CommandTarget,
    ) -> Result<ResolvedTarget, CommandError> {
        fixture.workspace.read_with(cx, |ws, cx| {
            ws.resolve_target(scope, target, false, HostReach::Target, cx)
        })
    }

    #[gpui::test]
    fn terminal_scope_rejects_an_editor_pane(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let file = fixture.dirs.data.join("note.txt");
        std::fs::write(&file, "text\n").unwrap();
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_file(file.to_string_lossy().into_owned(), false, window, cx)
        });
        let none = CommandTarget::default();
        let error = resolve(&fixture, cx, Scope::Terminal, &none).unwrap_err();
        assert_eq!(error.code, CommandErrorCode::Unavailable);
        assert!(resolve(&fixture, cx, Scope::Pane, &none).is_ok());
        assert!(resolve(&fixture, cx, Scope::Editor, &none).is_ok());
    }

    #[gpui::test]
    fn editor_scope_falls_back_to_an_editor_of_the_active_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_terminal(&fixture, cx);
        let none = CommandTarget::default();
        assert_eq!(
            resolve(&fixture, cx, Scope::Editor, &none)
                .unwrap_err()
                .code,
            CommandErrorCode::NoTarget
        );
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.split_focused(SplitDirection::Right, window, cx)
        });
        fixture.wait(cx, "the split pane", |ws, _| {
            ws.panes.terminals().count() == 2
        });
        let editor = fixture.workspace.update(cx, |ws, cx| {
            let (tab, focused) = ws.active_pane(cx).unwrap();
            let other = ws
                .tab_pane_ids(tab)
                .into_iter()
                .find(|pane| *pane != focused)
                .unwrap();
            let view = ws.new_editor_view(other, cx);
            ws.editors.insert(other, view);
            ws.panes.record_mut(other).public_id
        });
        let resolved = resolve(&fixture, cx, Scope::Editor, &none).unwrap();
        assert_eq!(resolved.pane, Some(pane_public(editor)));
        let focused = resolve(&fixture, cx, Scope::Pane, &none).unwrap();
        assert_ne!(focused.pane, resolved.pane);
    }

    #[gpui::test]
    fn hosts_behind_an_ssh_terminal(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_ssh_tab("blocked".into(), window, cx)
        });
        fixture.wait(cx, "the ssh pane", |ws, _| {
            ws.panes.ssh_links().count() == 1
        });
        let resolved = resolve(&fixture, cx, Scope::Terminal, &CommandTarget::default()).unwrap();
        assert_eq!(resolved.hosts, ["blocked"]);
    }

    #[gpui::test]
    fn hosts_behind_an_sftp_pane(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_terminal(&fixture, cx);
        fixture.workspace.update(cx, |ws, cx| {
            let (_, pane) = ws.active_pane(cx).unwrap();
            let session_id = "browser".to_string();
            ws.ssh_store(cx).update(cx, |store, cx| {
                store.begin(
                    session_id.clone(),
                    "files".to_string(),
                    "Files".to_string(),
                    crate::ssh_connection::ConnectionKind::Sftp,
                    Vec::new(),
                    cx,
                );
            });
            let view = ws.new_sftp_view(pane, session_id.clone(), "files".into(), "Files", cx);
            ws.panes.record_mut(pane).sftp =
                Some(crate::pane_record::SftpPane { view, session_id });
        });
        let resolved = resolve(&fixture, cx, Scope::Pane, &CommandTarget::default()).unwrap();
        assert_eq!(resolved.hosts, ["files"]);
    }

    #[gpui::test]
    fn hosts_behind_a_remote_editor(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let temp = fixture.root.join("remote.txt");
        std::fs::write(&temp, "server\n").unwrap();
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.open_remote_edit(
                "session".into(),
                "/srv/remote.txt".into(),
                "remote-host".into(),
                temp.to_string_lossy().into_owned(),
                window,
                cx,
            )
        });
        fixture.wait(cx, "the file to load", |ws, cx| {
            ws.editors.values().any(|e| e.read(cx).path().is_some())
        });
        let resolved = resolve(&fixture, cx, Scope::Editor, &CommandTarget::default()).unwrap();
        assert_eq!(resolved.hosts, ["remote-host"]);
    }

    #[gpui::test]
    fn tab_scope_reaches_the_hosts_behind_every_pane_of_the_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_terminal(&fixture, cx);
        fixture.workspace.update_in(cx, |ws, window, cx| {
            ws.split_focused(SplitDirection::Right, window, cx)
        });
        fixture.wait(cx, "the split pane", |ws, _| {
            ws.panes.terminals().count() == 2
        });
        fixture.workspace.update(cx, |ws, cx| {
            let (tab, focused) = ws.active_pane(cx).unwrap();
            let other = ws
                .tab_pane_ids(tab)
                .into_iter()
                .find(|pane| *pane != focused)
                .unwrap();
            let session_id = "browser".to_string();
            ws.ssh_store(cx).update(cx, |store, cx| {
                store.begin(
                    session_id.clone(),
                    "files".to_string(),
                    "Files".to_string(),
                    crate::ssh_connection::ConnectionKind::Sftp,
                    Vec::new(),
                    cx,
                );
            });
            let view = ws.new_sftp_view(other, session_id.clone(), "files".into(), "Files", cx);
            ws.panes.record_mut(other).sftp =
                Some(crate::pane_record::SftpPane { view, session_id });
        });
        let none = CommandTarget::default();
        let focused = resolve(&fixture, cx, Scope::Pane, &none).unwrap();
        assert!(focused.hosts.is_empty(), "the focused pane is local");
        let tab = resolve(&fixture, cx, Scope::Tab, &none).unwrap();
        assert_eq!(tab.hosts, ["files"]);
        assert!(tab.tab.is_some());
    }

    #[gpui::test]
    fn space_scope_accepts_a_tab_or_pane_in_the_open_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_terminal(&fixture, cx);
        let (tab, pane) = fixture.workspace.update(cx, |ws, cx| {
            let (tab, pane) = ws.active_pane(cx).unwrap();
            (ws.tab_id_of(tab, cx).unwrap(), ws.public_pane_id(pane))
        });
        let named = |tab: Option<&str>, pane: Option<&str>| CommandTarget {
            space: None,
            tab: tab.map(str::to_owned),
            pane: pane.map(str::to_owned),
        };
        let space = resolve(&fixture, cx, Scope::Space, &CommandTarget::default())
            .unwrap()
            .space;
        for target in [named(Some(&tab), None), named(None, Some(&pane))] {
            let resolved = resolve(&fixture, cx, Scope::Space, &target).unwrap();
            assert_eq!(resolved.space, space);
        }
        assert_eq!(
            resolve(
                &fixture,
                cx,
                Scope::Space,
                &named(None, Some("pane:unknown"))
            )
            .unwrap_err()
            .code,
            CommandErrorCode::NoTarget
        );
    }

    #[gpui::test]
    fn space_scope_rejects_a_tab_of_another_space(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let tab = fixture.workspace.update(cx, |ws, cx| {
            let other = ws.spaces.update(cx, |spaces, cx| {
                spaces.create("Other", crate::context::WorkspaceIdentity::Standalone, cx)
            });
            let active = ws.spaces.read(cx).active_id();
            ws.tabs.update(cx, |tabs, _| tabs.set_current_space(other));
            let tab = ws.tabs.update(cx, |tabs, cx| {
                tabs.open(
                    crate::pane_kind::PaneKind::Editor,
                    crate::tabs::TabData::default(),
                    cx,
                )
            });
            ws.tabs.update(cx, |tabs, _| tabs.set_current_space(active));
            ws.tab_id_of(tab, cx).unwrap()
        });
        let target = CommandTarget {
            tab: Some(tab),
            ..CommandTarget::default()
        };
        assert_eq!(
            resolve(&fixture, cx, Scope::Space, &target)
                .unwrap_err()
                .code,
            CommandErrorCode::Unavailable
        );
    }

    #[gpui::test]
    fn a_local_pane_has_no_hosts(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        open_terminal(&fixture, cx);
        let resolved = resolve(&fixture, cx, Scope::Terminal, &CommandTarget::default()).unwrap();
        assert!(resolved.hosts.is_empty());
        assert!(resolved.pane.is_some());
    }

    #[gpui::test]
    fn space_target_must_be_open_in_this_window(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        let (active, other) = fixture.workspace.update(cx, |ws, cx| {
            let other = ws.spaces.update(cx, |spaces, cx| {
                spaces.create("Other", crate::context::WorkspaceIdentity::Standalone, cx)
            });
            let spaces = ws.spaces.read(cx);
            let shared = |id| space_public(spaces.get(id).unwrap().shared_id);
            (shared(spaces.active_id()), shared(other))
        });
        let space = |id: &str| CommandTarget {
            space: Some(id.to_owned()),
            ..CommandTarget::default()
        };
        let open = resolve(&fixture, cx, Scope::Space, &space(&active)).unwrap();
        assert_eq!(open.space.as_deref(), Some(active.as_str()));
        assert_eq!(
            resolve(&fixture, cx, Scope::Space, &space(&other))
                .unwrap_err()
                .code,
            CommandErrorCode::Unavailable
        );
        assert_eq!(
            resolve(&fixture, cx, Scope::Space, &space("space:unknown"))
                .unwrap_err()
                .code,
            CommandErrorCode::NoTarget
        );
    }
}
