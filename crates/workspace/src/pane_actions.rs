// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane commands on `Workspace`: split, close, focus, zoom, move
//! (ADR 0002). The tree maths lives in [`crate::tiling`] /
//! [`crate::pane_ops`]; this module applies it to the live pane store and
//! reports problems through the notification center (no toasts).

use gpui::{App, Context, Window};
use labonair_commands_core::{CommandId, CommandTarget};
use labonair_notifications::Notification;
use labonair_settings::Settings as _;
use labonair_theme::PaneLayout;
use labonair_ui_kit::PaneLayoutStyle;

use crate::command_args::PaneLaunch;
use crate::pane::{CloseOutcome, PaneId, SplitDirection, WorkspaceLayout};
use crate::pane_kind::PaneKind;
use crate::pane_ops::DropZone;
use crate::tiling::{self, PxRect, SplitRejection, TilingMetrics, COMPACT_GAP};
use crate::Workspace;
use serde_json::Value;

pub(crate) fn dispatch_pane_action(
    workspace: &mut Workspace,
    pane: PaneId,
    command: CommandId,
    args: Value,
    cx: &mut App,
) {
    let pane = workspace.public_pane_id(pane);
    labonair_commands::dispatch_user_to(
        cx,
        command,
        args,
        CommandTarget {
            pane: Some(pane),
            ..CommandTarget::default()
        },
    );
}

/// Fallback container when nothing was painted yet (very first frame).
const DEFAULT_AREA: (f32, f32) = (1200.0, 800.0);

/// Where and how to split: the source pane, direction, whether to fall back
/// to another side when there is no room, the size ratio and whether the new
/// pane takes focus.
pub(crate) struct SplitRequest {
    pub(crate) source: PaneId,
    pub(crate) dir: SplitDirection,
    pub(crate) fallback: bool,
    pub(crate) ratio: Option<f32>,
    pub(crate) focus: bool,
}

impl Workspace {
    /// The pane layout style and the matching tiling metrics (gap in px).
    pub(crate) fn pane_style(&self, cx: &gpui::App) -> (PaneLayoutStyle, TilingMetrics) {
        let metrics = self.theme.read(cx).metrics();
        match metrics.pane_layout {
            PaneLayout::Comfortable => (
                PaneLayoutStyle::Comfortable,
                TilingMetrics {
                    gap: metrics.pane_gap(),
                    ..TilingMetrics::comfortable()
                },
            ),
            PaneLayout::Compact => (
                PaneLayoutStyle::Compact,
                TilingMetrics {
                    gap: COMPACT_GAP,
                    ..TilingMetrics::comfortable()
                },
            ),
        }
    }

    /// The painted pane area as a pixel rectangle in window coordinates.
    pub(crate) fn pane_container_px(&self) -> PxRect {
        match self.pane_ui.area.get() {
            Some(b) => PxRect::new(
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            ),
            None => PxRect::new(0.0, 0.0, DEFAULT_AREA.0, DEFAULT_AREA.1),
        }
    }

    pub(crate) fn notify_pane_problem(&self, title: &str, message: &str, cx: &mut Context<Self>) {
        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::problem_titled(
                    &crate::problems::OPERATION_WARNING,
                    title.to_string(),
                    message.to_string(),
                )
                .source("workspace")
                .dedupe_key(format!("pane:{title}")),
                cx,
            );
        });
    }

    /// Split the focused pane of the active tab. `Right`/`Down` are explicit
    /// requests that fall back to the other axis when the requested one has
    /// no room; `Left`/`Up` never fall back.
    #[cfg(test)]
    pub(crate) fn split_focused(
        &mut self,
        dir: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, pane)) = self.active_pane(cx) else {
            return;
        };
        let fallback = matches!(dir, SplitDirection::Right | SplitDirection::Down);
        self.split_pane_dir(pane, dir, fallback, window, cx);
    }

    /// Split `source` with a new pane of the same kind on the `dir` edge.
    #[cfg(test)]
    fn split_pane_dir(
        &mut self,
        source: PaneId,
        dir: SplitDirection,
        fallback: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A tab the server stores changes when its push arrives.
        let outcome = match self.split_through_server(source, dir, fallback, cx) {
            Some(outcome) => outcome,
            None => self
                .try_split_pane(
                    SplitRequest {
                        source,
                        dir,
                        fallback,
                        ratio: None,
                        focus: true,
                    },
                    None,
                    window,
                    cx,
                )
                .map(|_| ()),
        };
        if let Err((title, message)) = outcome {
            self.notify_pane_problem(title, &message, cx);
        }
    }

    /// Check that `source` can be split on the `dir` edge (falling back to the
    /// other axis when `fallback`) and return the plain result on a copy of
    /// the tab's layout with `new_id` as the new pane, plus the edge used.
    pub(crate) fn plan_split(
        &self,
        tab: u64,
        source: PaneId,
        dir: SplitDirection,
        fallback: bool,
        new_id: PaneId,
        cx: &App,
    ) -> Result<(WorkspaceLayout, SplitDirection), (&'static str, String)> {
        const CANNOT: &str = "Pane cannot be split";
        if !self.pane_kind(source, cx).can_split() {
            return Err((CANNOT, "This pane can be moved but not split.".to_string()));
        }
        let Some(mut candidate) = self.layouts.get(&tab).cloned() else {
            return Err((CANNOT, "The tab has no panes.".to_string()));
        };
        let (_, metrics) = self.pane_style(cx);
        let container = self.pane_container_px();
        let mut alloc = crate::pane::next_id;
        let mut used = dir;
        let mut result = tiling::try_split(
            &mut candidate,
            source,
            new_id,
            dir,
            &mut alloc,
            container,
            &metrics,
        );
        if fallback && result == Err(SplitRejection::NoRoom) {
            used = match dir {
                SplitDirection::Right | SplitDirection::Left => SplitDirection::Down,
                _ => SplitDirection::Right,
            };
            result = tiling::try_split(
                &mut candidate,
                source,
                new_id,
                used,
                &mut alloc,
                container,
                &metrics,
            );
        }
        match result {
            Ok(()) => Ok((candidate, used)),
            Err(SplitRejection::NoRoom) => Err((
                "No room to split",
                "A pane needs at least 240 x 120 px. Close a pane or enlarge the window."
                    .to_string(),
            )),
            Err(_) => Err((CANNOT, "The pane cannot be split here.".to_string())),
        }
    }

    /// The split itself, returning the new pane or `(title, message)`.
    /// Without `focus` the focused pane and active tab stay as they are.
    pub(crate) fn try_split_pane(
        &mut self,
        request: SplitRequest,
        launch: Option<&PaneLaunch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, (&'static str, String)> {
        let SplitRequest {
            source,
            dir,
            fallback,
            ratio,
            focus,
        } = request;
        const CANNOT: &str = "Pane cannot be split";
        let Some(tab) = self.tab_of_pane(source) else {
            return Err((CANNOT, "The pane is not part of a tab.".to_string()));
        };
        let new_id = crate::pane::next_id();
        let (mut candidate, _) = self.plan_split(tab, source, dir, fallback, new_id, cx)?;
        let previous = self.layouts.get(&tab).and_then(|l| l.active);
        if let Some(before) = self.layouts.get(&tab) {
            self.settle_layout(before, &mut candidate, Some(source), cx);
        }
        if let Some(ratio) = ratio {
            candidate.group.set_pair_ratio(source, new_id, ratio);
        }
        if let Err(error) = self.spawn_pane_clone(source, new_id, launch, window, cx) {
            let message = match error {
                crate::pane_items::SplitCloneError::Unsupported(m) => m.to_string(),
                crate::pane_items::SplitCloneError::Failed(m) => m,
            };
            return Err(("Pane could not be split", message));
        }
        if !focus {
            if let Some(previous) = previous {
                candidate.set_active(previous);
            }
        }
        self.layouts.insert(tab, candidate);
        self.record_pane_icon_open(tab, new_id);
        self.pane_ui.zoom.clear(tab);
        self.pane_ui.fresh_pane = Some(new_id);
        self.sync_tab_kind(tab, cx);
        if focus {
            // A targeted split may be in another tab; the default one is not.
            if self.tabs.read(cx).active_id() == tab {
                self.focus_pane(new_id, window, cx);
            } else {
                self.activate_pane(new_id, window, cx);
            }
        }
        cx.notify();
        Ok(new_id)
    }

    /// Carry the user's dragged dividers from `before` into `after` and, with
    /// `workspace.autobalanceSplits` on, equalise the other panes (see
    /// [`crate::pane_balance`]). `anchor` is the pane new content went beside;
    /// if equalising around it would push a pane below the minimum size, the
    /// plain result of the operation stays.
    pub(crate) fn settle_layout(
        &self,
        before: &WorkspaceLayout,
        after: &mut WorkspaceLayout,
        anchor: Option<PaneId>,
        cx: &App,
    ) {
        let balance = self.effective_balance(before, after, anchor, cx);
        after.group.settle(&before.group, anchor, balance);
    }

    /// Whether [`Self::settle_layout`] equalises the panes around a change:
    /// `workspace.autobalanceSplits` is on and, for new content beside
    /// `anchor`, no pane would fall below the minimum size. The same decision
    /// is sent with a pane intent, so the server settles the sizes alike.
    pub(crate) fn effective_balance(
        &self,
        before: &WorkspaceLayout,
        after: &WorkspaceLayout,
        anchor: Option<PaneId>,
        cx: &App,
    ) -> bool {
        let balance = labonair_settings::WorkspaceSettings::try_get(cx)
            .is_some_and(|settings| settings.autobalance_splits());
        if !balance || anchor.is_none() {
            return balance;
        }
        let mut settled = after.clone();
        settled.group.settle(&before.group, anchor, true);
        let (_, metrics) = self.pane_style(cx);
        let container = self.pane_container_px();
        let solve = |layout: &WorkspaceLayout| tiling::solve(&layout.group, container, metrics.gap);
        tiling::respects_minimum(&solve(before), &solve(&settled), &metrics)
    }

    /// Keep the tab's kind equal to the kind of its first pane (the tab strip
    /// and tab-level lookups read it).
    pub(crate) fn sync_tab_kind(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(first) = self
            .layouts
            .get(&tab)
            .and_then(|l| l.leaves().first().copied())
        else {
            return;
        };
        let kind = self.pane_kind(first, cx);
        self.tabs
            .update(cx, |tabs, cx| tabs.set_kind(tab, kind, cx));
    }

    /// Make `pane` the focused pane of its tab and select that tab.
    pub(crate) fn activate_pane(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_of_pane(pane) else {
            return;
        };
        if let Some(layout) = self.layouts.get_mut(&tab) {
            layout.set_active(pane);
        }
        self.record_pane_icon_focus(tab, pane);
        // Focusing a pane other than the zoomed one (focus-move keys) ends the
        // zoom, so the active pane is always the visible one.
        if self.pane_ui.zoom.zoomed(tab).is_some_and(|z| z != pane) {
            self.pane_ui.zoom.clear(tab);
        }
        if self.tabs.read(cx).active_id() != tab {
            self.tabs.update(cx, |s, cx| s.set_active(tab, cx));
        }
        self.acknowledge_agent_badges(tab, cx);
        self.focus_pane(pane, window, cx);
        cx.notify();
    }

    /// `Close Pane`: the last pane of a tab closes the tab.
    pub(crate) fn close_pane_id(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.close_target_of_pane(pane) {
            drop(self.request_close_target(target, window, cx));
        }
    }

    /// An editor pane asks first only when it is the last view of a dirty
    /// document: closing one of several panes never loses edits.
    pub(crate) fn pane_close_needs_confirmation(&self, pane: PaneId, cx: &gpui::App) -> bool {
        if self.pane_close_ends_foreground_job(pane, cx) {
            return true;
        }
        if self.pane_kind(pane, cx) != PaneKind::Editor {
            return false;
        }
        let Some(slot) = self.editor_slot_of_pane(pane) else {
            return false;
        };
        self.editor_unsaved(slot, cx) && !self.document_shown_elsewhere(slot, pane)
    }

    /// Whether another pane (in any tab) shows the document of `slot`.
    pub(crate) fn document_shown_elsewhere(&self, slot: u64, except: PaneId) -> bool {
        self.layouts
            .values()
            .flat_map(|l| l.leaves())
            .any(|p| p != except && self.editor_slot_of_pane(p) == Some(slot))
    }

    pub(crate) fn do_close_pane(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waited = self
            .closing
            .resolve(crate::close_commands::CloseTarget::Pane(pane));
        self.close_pane_now(pane, window, cx);
        if waited {
            self.advance_pending_close(window, cx);
        }
    }

    fn close_pane_now(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_of_pane(pane) else {
            return;
        };
        // The spatial neighbour (left, above, right, below) receives focus.
        let preferred = {
            let (_, metrics) = self.pane_style(cx);
            let solved = self
                .layouts
                .get(&tab)
                .map(|l| tiling::solve(&l.group, self.pane_container_px(), metrics.gap));
            solved.and_then(|s| {
                [
                    SplitDirection::Left,
                    SplitDirection::Up,
                    SplitDirection::Right,
                    SplitDirection::Down,
                ]
                .into_iter()
                .find_map(|d| tiling::neighbor(&s.panes, pane, d, false))
            })
        };
        // A tab the server stores closes the pane when the push arrives.
        if self.close_through_server(tab, pane, preferred, cx) {
            return;
        }
        let before = self.layouts.get(&tab).cloned();
        let outcome = self
            .layouts
            .get_mut(&tab)
            .map(|l| l.close_pane(pane))
            .unwrap_or(CloseOutcome::NotFound);
        if let (CloseOutcome::Closed { .. }, Some(before)) = (outcome, before) {
            if let Some(mut after) = self.layouts.remove(&tab) {
                self.settle_layout(&before, &mut after, None, cx);
                self.layouts.insert(tab, after);
            }
        }
        match outcome {
            CloseOutcome::LastPane => self.request_close(tab, window, cx),
            CloseOutcome::Closed { new_active } => {
                self.pane_ui.zoom.clear(tab);
                let closing = self
                    .tabs
                    .read(cx)
                    .get(tab)
                    .cloned()
                    .and_then(|t| self.closing_ref(&t, cx));
                self.retire_any_pane(pane, closing, cx);
                if let Some(layout) = self.layouts.get_mut(&tab) {
                    layout.set_active(preferred.unwrap_or(new_active));
                }
                self.record_pane_icon_close(tab, pane);
                self.sync_tab_kind(tab, cx);
                self.sync_tab_dirty(tab, cx);
                let focus = self.focused_pane(tab);
                self.focus_pane(focus, window, cx);
                cx.notify();
            }
            CloseOutcome::NotFound => {}
        }
    }

    /// Close the focused pane of the active tab (`pane::Close`).
    pub(crate) fn close_focused_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, pane)) = self.active_pane(cx) {
            self.close_pane_id(pane, window, cx);
        }
    }

    /// Move focus to the spatial neighbour of `pane` in `tab`.
    pub(crate) fn focus_pane_dir(
        &mut self,
        tab: u64,
        pane: PaneId,
        dir: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (_, metrics) = self.pane_style(cx);
        let Some(layout) = self.layouts.get(&tab) else {
            return;
        };
        let solved = tiling::solve(&layout.group, self.pane_container_px(), metrics.gap);
        if let Some(target) = tiling::neighbor(&solved.panes, pane, dir, false) {
            self.activate_pane(target, window, cx);
        }
    }

    /// Cycle focus through the panes of `tab`, starting at `pane`.
    pub(crate) fn focus_pane_cycle(
        &mut self,
        tab: u64,
        pane: PaneId,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.tab_pane_ids(tab);
        if let Some(target) = tiling::cycle_focus(&order, pane, forward) {
            self.activate_pane(target, window, cx);
        }
    }

    /// Toggle the zoom overlay of `pane` (needs two or more panes).
    pub(crate) fn toggle_zoom_of(
        &mut self,
        tab: u64,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layouts.get(&tab).map_or(0, |l| l.len()) < 2 {
            return;
        }
        if let Some(layout) = self.layouts.get_mut(&tab) {
            layout.set_active(pane);
        }
        self.record_pane_icon_focus(tab, pane);
        self.pane_ui.zoom.toggle(tab, pane);
        self.focus_pane(pane, window, cx);
        cx.notify();
    }

    /// Swap `pane` with its neighbour in `dir` (`pane::MovePane*`).
    pub(crate) fn move_pane_dir(
        &mut self,
        tab: u64,
        pane: PaneId,
        dir: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (_, metrics) = self.pane_style(cx);
        let Some(layout) = self.layouts.get(&tab) else {
            return;
        };
        let solved = tiling::solve(&layout.group, self.pane_container_px(), metrics.gap);
        let Some(target) = tiling::neighbor(&solved.panes, pane, dir, false) else {
            return;
        };
        if self.move_through_server(tab, pane, target, DropZone::Centre, cx) {
            return;
        }
        let mut alloc = crate::pane::next_id;
        if let Some(layout) = self.layouts.get_mut(&tab) {
            if layout.move_pane(pane, target, DropZone::Centre, &mut alloc) {
                self.pane_ui.zoom.clear(tab);
                self.sync_tab_kind(tab, cx);
                self.focus_pane(pane, window, cx);
                cx.notify();
            }
        }
    }

    /// Set the tab's dirty marker from every editor document in its tree.
    pub(crate) fn sync_tab_dirty(&mut self, tab: u64, cx: &mut Context<Self>) {
        let dirty = self.tab_pane_ids(tab).into_iter().any(|p| {
            self.editor_slot_of_pane(p)
                .is_some_and(|slot| self.editor_unsaved(slot, cx))
        });
        self.tabs
            .update(cx, |tabs, cx| tabs.set_dirty(tab, dirty, cx));
    }

    /// The tab holding the single instance of a singleton kind, if open. The
    /// pane store is authoritative (a singleton may live inside a group);
    /// the tab-kind scan covers tabs that were never rendered yet. When the
    /// pane sits in a group it becomes that tab's focused pane.
    pub(crate) fn find_singleton_tab(&mut self, kind: PaneKind, cx: &gpui::App) -> Option<u64> {
        if let Some(pane) = self.panes.find_singleton(kind) {
            if let Some(tab) = self.tab_of_pane(pane) {
                if let Some(layout) = self.layouts.get_mut(&tab) {
                    layout.set_active(pane);
                }
                self.record_pane_icon_focus(tab, pane);
                return Some(tab);
            }
        }
        self.tabs
            .read(cx)
            .tabs()
            .iter()
            .find(|t| t.kind == kind)
            .map(|t| t.id)
    }
}
