// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Execution of [`WorkspaceRequest`]s on the live workspace (ADR 0034): public
//! ids, explicit targets and pane labels. A command given a target acts on
//! exactly that item and does not move focus unless an argument asks for it.

use gpui::{Context, Window};
use labonair_command_palette_core::{
    CommandError, CommandInvocation, CommandOrigin, CommandResult, CommandTarget,
};
use labonair_hosts::HostOpenRequest;
use serde_json::{json, Value};

use crate::command_args::{
    resolve_pane, PaneCandidate, PaneLaunch, Program, TabSelector, WorkspaceRequest, RESIZE_STEP,
};
use crate::pane::{PaneId, SplitDirection, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::tabs::{TabData, TabKind};
use crate::PaneEntry;
use crate::Workspace;

fn space_public(id: labonair_workspace_storage::SpaceId) -> String {
    format!("space:{}", id.as_uuid())
}

fn tab_public(id: labonair_workspace_storage::TabId) -> String {
    format!("tab:{}", id.as_uuid())
}

fn pane_public(id: labonair_workspace_storage::PaneId) -> String {
    format!("pane:{}", id.as_uuid())
}

/// A front end where a human sees notifications and expects today's behaviour.
fn interactive(call: &CommandInvocation) -> bool {
    call.target.is_empty()
        && matches!(
            call.origin,
            CommandOrigin::Key | CommandOrigin::Menu | CommandOrigin::Palette
        )
}

fn reject_target(call: &CommandInvocation) -> Result<(), CommandError> {
    if call.target.is_empty() {
        Ok(())
    } else {
        Err(CommandError::unavailable(
            "this command does not accept an explicit target",
        ))
    }
}

impl Workspace {
    /// Run one parsed workspace command.
    pub(crate) fn run_request(
        &mut self,
        request: WorkspaceRequest,
        call: &CommandInvocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        match request {
            WorkspaceRequest::NewTerminal(launch) => {
                if interactive(call) && launch == PaneLaunch::default() {
                    self.new_terminal_tab(window, cx);
                    return Ok(Value::Null);
                }
                self.new_terminal_with(launch, &call.target, window, cx)
            }
            WorkspaceRequest::Split {
                direction,
                launch,
                ratio,
            } => {
                if interactive(call) && launch == PaneLaunch::default() && ratio.is_none() {
                    self.split(direction, window, cx);
                    return Ok(Value::Null);
                }
                let (tab, source) = self.target_pane(&call.target, cx)?;
                self.split_with(
                    tab,
                    source,
                    direction,
                    launch,
                    ratio,
                    &call.target,
                    window,
                    cx,
                )
            }
            WorkspaceRequest::Resize { direction, amount } => {
                let (tab, pane) = match self.target_pane(&call.target, cx) {
                    Ok(found) => found,
                    // A resize key with nothing to resize stays silent.
                    Err(_) if interactive(call) => return Ok(Value::Null),
                    Err(error) => return Err(error),
                };
                let step = amount.unwrap_or(RESIZE_STEP);
                let delta = match direction {
                    SplitDirection::Left | SplitDirection::Up => -step,
                    SplitDirection::Right | SplitDirection::Down => step,
                };
                let moved = self
                    .layouts
                    .get_mut(&tab)
                    .is_some_and(|l| l.nudge(pane, direction.axis(), delta));
                if moved {
                    self.save_session_soon(cx);
                    cx.notify();
                }
                Ok(json!({ "moved": moved }))
            }
            // WP6: for `Cli`/`Mcp` origins, SSH panes must additionally pass
            // the host's `block_agent_access` check before anything is sent
            // (`SendText`, `SendKey`, and `input` of the create commands).
            WorkspaceRequest::SendText(text) => {
                let view = self.target_terminal(&call.target, cx)?;
                view.update(cx, |view, cx| view.send_text(&text, cx));
                Ok(Value::Null)
            }
            WorkspaceRequest::SendKey(key) => {
                let keystroke = gpui::Keystroke::parse(&key)
                    .map_err(|error| CommandError::bad_args(error.to_string()))?;
                let view = self.target_terminal(&call.target, cx)?;
                if view.update(cx, |view, cx| view.process_keystroke(&keystroke, cx)) {
                    Ok(Value::Null)
                } else {
                    Err(CommandError::bad_args(format!(
                        "`{key}` has no terminal encoding"
                    )))
                }
            }
            WorkspaceRequest::SetLabel(label) => {
                let (_, pane) = self.target_pane(&call.target, cx)?;
                self.set_pane_label(pane, label, cx);
                Ok(json!({ "pane": self.public_pane_id(pane) }))
            }
            WorkspaceRequest::SelectTab(selector) => {
                reject_target(call)?;
                let tabs = self.tabs.read(cx);
                let found = match &selector {
                    TabSelector::Index(index) => tabs.tabs().get(index - 1),
                    TabSelector::Id(id) => {
                        tabs.tabs().iter().find(|t| tab_public(t.shared_id) == *id)
                    }
                };
                let Some((id, space)) = found.map(|t| (t.id, t.space_id)) else {
                    return Err(CommandError::no_target("no such tab"));
                };
                if space != self.spaces.read(cx).active_id() {
                    self.switch_space(space, cx);
                    if space != self.spaces.read(cx).active_id() {
                        return Err(CommandError::unavailable(
                            "the tab's Space is still being opened",
                        ));
                    }
                }
                self.reveal_tab(id, window, cx);
                Ok(Value::Null)
            }
            WorkspaceRequest::RenameTab(label) => {
                let Some(label) = label else {
                    if !call.target.is_empty() {
                        return Err(CommandError::bad_args("`label` is required with a target"));
                    }
                    self.rename_active_tab(window, cx);
                    return Ok(Value::Null);
                };
                let tab = self.target_tab(&call.target, cx)?;
                let title = (!label.is_empty()).then_some(label);
                self.tabs
                    .update(cx, |tabs, cx| tabs.set_custom_title(tab, title, cx));
                self.save_session_soon(cx);
                Ok(Value::Null)
            }
            WorkspaceRequest::OpenProject(path) => {
                reject_target(call)?;
                match path {
                    None => self.request_open_project(cx),
                    Some(path) if path.is_dir() => {
                        self.open_or_create_project_space(path, cx);
                    }
                    Some(path) => {
                        return Err(CommandError::no_target(format!(
                            "`{}` is not a directory",
                            path.display()
                        )))
                    }
                }
                Ok(Value::Null)
            }
            WorkspaceRequest::OpenFile(path) => {
                reject_target(call)?;
                if !path.is_file() {
                    return Err(CommandError::no_target(format!(
                        "`{}` is not a file",
                        path.display()
                    )));
                }
                self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
                Ok(Value::Null)
            }
        }
    }

    /// Open a saved host by id (`tab::NewSsh` / `tab::NewSftp {host}`).
    pub(crate) fn open_host_command(
        &mut self,
        request: HostOpenRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        if !self.host_view.host_ids(cx).contains(&request.host_id) {
            return Err(CommandError::no_target("no saved host has this id"));
        }
        self.open_host_request(request, window, cx);
        Ok(Value::Null)
    }

    // ── Public ids and targets ─────────────────────────────────────────

    /// `pane:<uuid>` of `pane`, minted on first use and persisted with the
    /// shared pane record while shared storage is available.
    pub(crate) fn public_pane_id(&mut self, pane: PaneId) -> String {
        pane_public(*self.shared_pane_ids.entry(pane).or_default())
    }

    /// `space:` targets need shared storage, and only the Space this window
    /// has open can be named.
    fn check_space_target(
        &self,
        target: &CommandTarget,
        cx: &Context<Self>,
    ) -> Result<(), CommandError> {
        let Some(wanted) = &target.space else {
            return Ok(());
        };
        if !self.shared_ready {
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

    fn pane_candidates(&self, cx: &Context<Self>) -> Vec<PaneCandidate> {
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
                    id: self.shared_pane_ids.get(&pane).copied().map(pane_public),
                    label: self.pane_labels.get(&pane).cloned(),
                    focused: pane == focused,
                });
            }
        }
        candidates
    }

    /// `(tab, pane)` named by `target`, or the focused pane.
    fn target_pane(
        &self,
        target: &CommandTarget,
        cx: &Context<Self>,
    ) -> Result<(u64, PaneId), CommandError> {
        self.check_space_target(target, cx)?;
        let active = self.active_pane(cx).map(|(tab, _)| tab);
        let candidates = self.pane_candidates(cx);
        resolve_pane(&candidates, target, active).map(|c| (c.tab_key, c.pane))
    }

    fn target_tab(&self, target: &CommandTarget, cx: &Context<Self>) -> Result<u64, CommandError> {
        self.target_pane(target, cx).map(|(tab, _)| tab)
    }

    fn target_terminal(
        &self,
        target: &CommandTarget,
        cx: &Context<Self>,
    ) -> Result<gpui::Entity<crate::views::terminal::TerminalView>, CommandError> {
        let (_, pane) = self.target_pane(target, cx)?;
        self.panes
            .get(&pane)
            .map(|entry| entry.view.clone())
            .ok_or_else(|| CommandError::unavailable("the pane is not a terminal"))
    }

    // ── Pane labels ────────────────────────────────────────────────────

    pub(crate) fn set_pane_label(
        &mut self,
        pane: PaneId,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match label {
            Some(label) => self.pane_labels.insert(pane, label),
            None => self.pane_labels.remove(&pane),
        };
        self.sync_pane_meta(cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    // ── Creating terminals ─────────────────────────────────────────────

    fn created(&mut self, tab: u64, pane: PaneId, cx: &mut Context<Self>) -> Value {
        let ids = self
            .tabs
            .read(cx)
            .get(tab)
            .map(|t| (t.shared_id, t.space_id));
        let Some((tab_id, space)) = ids else {
            return Value::Null;
        };
        let space = self
            .spaces
            .read(cx)
            .get(space)
            .map(|s| space_public(s.shared_id));
        let pane = self.public_pane_id(pane);
        self.save_session_soon(cx);
        json!({
            "space": space.filter(|_| self.shared_ready),
            "tab": tab_public(tab_id),
            "pane": pane,
        })
    }

    fn new_terminal_with(
        &mut self,
        launch: PaneLaunch,
        target: &CommandTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        // A tab or pane target only names the Space, which must be the open one.
        if target.tab.is_some() || target.pane.is_some() {
            let (tab, _) = self.target_pane(target, cx)?;
            let space = self.tabs.read(cx).get(tab).map(|t| t.space_id);
            if space != Some(self.spaces.read(cx).active_id()) {
                return Err(CommandError::unavailable(
                    "that Space is not open in this window",
                ));
            }
        } else {
            self.check_space_target(target, cx)?;
        }
        check_cwd(&launch)?;
        let focus = launch.focus.unwrap_or(target.is_empty());
        let cwd = launch.cwd.clone().or_else(|| self.terminal_spawn_cwd(cx));
        let argv = match &launch.program {
            Some(Program::Argv(argv)) => Some(argv.as_slice()),
            _ => None,
        };
        let Some((session_id, handle, scrollback_id)) =
            self.spawn_session_with(cwd.clone(), None, None, argv, cx)
        else {
            return Err(CommandError::failed("the terminal could not be started"));
        };
        if let Some(Program::Input(input)) = &launch.program {
            let _ = handle.write(input.as_bytes());
        }
        let pane = crate::pane::next_id();
        let tab = self.tabs.update(cx, |tabs, cx| {
            let data = TabData {
                session_id: Some(session_id),
                cwd,
                ..TabData::default()
            };
            if focus {
                tabs.open(TabKind::Workspace, data, cx)
            } else {
                tabs.open_in_background(TabKind::Workspace, data, cx)
            }
        });
        let view = self.new_terminal_view(handle, window, cx);
        self.panes.insert(
            pane,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.register_pane(pane, PaneKind::Terminal);
        self.layouts.insert(tab, WorkspaceLayout::new(pane));
        self.set_pane_label(pane, launch.label, cx);
        if focus {
            self.focus_active(window, cx);
        }
        Ok(self.created(tab, pane, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn split_with(
        &mut self,
        tab: u64,
        source: PaneId,
        direction: SplitDirection,
        launch: PaneLaunch,
        ratio: Option<f32>,
        target: &CommandTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommandResult {
        let wants_terminal = launch.cwd.is_some() || launch.program.is_some();
        if wants_terminal && !self.panes.contains_key(&source) {
            return Err(CommandError::bad_args(
                "`cwd`, `argv` and `input` need a terminal pane",
            ));
        }
        if self.pane_ssh_host(source).is_some()
            && (launch.cwd.is_some() || matches!(launch.program, Some(Program::Argv(_))))
        {
            return Err(CommandError::unavailable(
                "`cwd` and `argv` are not available for SSH panes",
            ));
        }
        check_cwd(&launch)?;
        let focus = launch.focus.unwrap_or(target.is_empty());
        let fallback = matches!(direction, SplitDirection::Right | SplitDirection::Down);
        let space = self.tabs.read(cx).get(tab).map(|t| t.space_id);
        if let Some(space) = space.filter(|s| focus && *s != self.spaces.read(cx).active_id()) {
            self.switch_space(space, cx);
        }
        let pane = self
            .try_split_pane(
                source,
                direction,
                fallback,
                Some(&launch),
                ratio,
                focus,
                window,
                cx,
            )
            .map_err(|problem| CommandError::failed(problem.1))?;
        self.set_pane_label(pane, launch.label, cx);
        Ok(self.created(tab, pane, cx))
    }
}

fn check_cwd(launch: &PaneLaunch) -> Result<(), CommandError> {
    match &launch.cwd {
        Some(cwd) if !std::path::Path::new(cwd).is_dir() => Err(CommandError::bad_args(format!(
            "`{cwd}` is not a directory"
        ))),
        _ => Ok(()),
    }
}
