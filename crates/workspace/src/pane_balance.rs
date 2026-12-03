// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Divider bookkeeping after a pane opens or closes
//! (`workspace.autobalanceSplits`).
//!
//! A divider the user moved (drag or keyboard resize) is *pinned* until the
//! axis is reset (`pane::ResetPaneSizes`, double-click on a divider). With
//! autobalance on, every pinned divider keeps its position within its axis
//! and the members between two pins (or a pin and the edge) share that span
//! evenly; an axis without pins is split evenly. With it off the sizes the
//! tree operation produced are left alone and only the pins are carried over.
//!
//! The pins are runtime state: snapshots store flexes only, and a rebuilt
//! axis with uneven flexes counts as pinned throughout
//! ([`PaneAxis::with_flexes`]).

use crate::pane::PaneId;
use crate::pane_group::{Member, PaneAxis, PaneGroup};

impl PaneGroup {
    /// Carry the pins of `before` over to this tree, which is `before` after
    /// panes were added or removed, and with `balance` equalise everything
    /// between them. `anchor` is the pane new content was inserted beside: new
    /// members next to a pinned divider belong to the anchor's side of it.
    pub(crate) fn settle(&mut self, before: &PaneGroup, anchor: Option<PaneId>, balance: bool) {
        if let (Some(root), Some(old)) = (&mut self.root, &before.root) {
            settle_member(root, old, anchor, balance);
        }
    }
}

fn find_axis(m: &Member, id: PaneId) -> Option<&PaneAxis> {
    let Member::Axis(ax) = m else { return None };
    if ax.id == id {
        return Some(ax);
    }
    ax.members.iter().find_map(|c| find_axis(c, id))
}

fn settle_member(m: &mut Member, before: &Member, anchor: Option<PaneId>, balance: bool) {
    let Member::Axis(ax) = m else { return };
    for child in &mut ax.members {
        settle_member(child, before, anchor, balance);
    }
    // An axis the operation created (or brought in from another tab) keeps
    // its own sizes and pins.
    let Some(old) = find_axis(before, ax.id) else {
        return;
    };
    // Without balancing, a gained member means the operation equalised the
    // axis, which discards the user's dividers.
    let pins = if !balance && ax.members.len() > old.members.len() {
        Vec::new()
    } else {
        carried_pins(old, ax, anchor)
    };
    let n = ax.members.len();
    ax.pinned = vec![false; n.saturating_sub(1)];
    for &(boundary, _) in &pins {
        ax.pinned[boundary] = true;
    }
    if balance {
        let (mut start, mut from) = (0, 0.0);
        for (end, to) in pins
            .iter()
            .map(|&(boundary, position)| (boundary + 1, position))
            .chain([(n, 1.0)])
        {
            let share = (to - from) / (end - start) as f32;
            ax.flexes[start..end].fill(share);
            (start, from) = (end, to);
        }
    }
}

/// The pinned dividers of `old` that still separate something in `new`, as
/// `(boundary index in new, position within the axis)`, in order. Dividers
/// that fall together (the pane between them closed) meet halfway.
fn carried_pins(old: &PaneAxis, new: &PaneAxis, anchor: Option<PaneId>) -> Vec<(usize, f32)> {
    let old_leaves: Vec<Vec<PaneId>> = old.members.iter().map(Member::leaves).collect();
    let mut found: Vec<(usize, f32, u32)> = Vec::new();
    for k in 0..old.members.len().saturating_sub(1) {
        if !old.is_pinned(k) {
            continue;
        }
        let before_side = |pane: &PaneId| {
            old_leaves
                .iter()
                .position(|leaves| leaves.contains(pane))
                .map(|member| member <= k)
        };
        let anchor_side = anchor.as_ref().and_then(before_side);
        let sides: Vec<Option<bool>> = new
            .members
            .iter()
            .map(|member| {
                let leaves = member.leaves();
                let known: Vec<bool> = leaves.iter().filter_map(before_side).collect();
                match known.first() {
                    Some(_) => Some(known.contains(&true)),
                    None => anchor_side,
                }
            })
            .collect();
        let (Some(last_before), Some(first_after)) = (
            sides.iter().rposition(|s| *s == Some(true)),
            sides.iter().position(|s| *s == Some(false)),
        ) else {
            continue;
        };
        if last_before >= first_after {
            continue;
        }
        let position: f32 = old.flexes[..=k].iter().sum();
        match found.last_mut() {
            Some((boundary, sum, count)) if *boundary >= last_before => {
                *sum += position;
                *count += 1;
            }
            _ => found.push((last_before, position, 1)),
        }
    }
    found
        .into_iter()
        .map(|(boundary, sum, count)| (boundary, sum / count as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::{SplitAxis, WorkspaceLayout};
    use crate::pane_group::SplitDirection;

    /// `[1 | 2 | 3]`, axis id 100.
    fn row() -> WorkspaceLayout {
        let mut l = WorkspaceLayout::new(1);
        let mut alloc = || 100;
        assert!(l.split_pane(1, 2, SplitDirection::Right, &mut alloc));
        assert!(l.split_pane(2, 3, SplitDirection::Right, &mut alloc));
        l
    }

    fn flexes(l: &WorkspaceLayout, axis: PaneId) -> Vec<f32> {
        let root = l.group.root.as_ref().expect("root");
        find_axis(root, axis).expect("axis").flexes.clone()
    }

    fn assert_flexes(l: &WorkspaceLayout, axis: PaneId, expected: &[f32]) {
        let got = flexes(l, axis);
        assert!(
            got.len() == expected.len()
                && got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4),
            "{got:?} != {expected:?}"
        );
        l.validate().expect("valid tree");
    }

    fn split(
        l: &WorkspaceLayout,
        target: PaneId,
        new: PaneId,
        dir: SplitDirection,
        balance: bool,
    ) -> WorkspaceLayout {
        let mut after = l.clone();
        let mut alloc = || 200 + new;
        assert!(after.split_pane(target, new, dir, &mut alloc));
        after.group.settle(&l.group, Some(target), balance);
        after
    }

    fn close(l: &WorkspaceLayout, pane: PaneId, balance: bool) -> WorkspaceLayout {
        let mut after = l.clone();
        after.close_pane(pane);
        after.group.settle(&l.group, None, balance);
        after
    }

    #[test]
    fn untouched_axes_are_even_after_open_and_close() {
        let l = split(&row(), 3, 4, SplitDirection::Right, true);
        assert_flexes(&l, 100, &[0.25; 4]);
        assert_flexes(&close(&l, 2, true), 100, &[1.0 / 3.0; 3]);
    }

    #[test]
    fn a_dragged_divider_stays_put_when_a_pane_opens() {
        let mut l = row();
        assert!(l.set_boundary(100, 0, 0.5)); // [.5 | .167 | .333]

        // Open on the far side: the divider after pane 1 stays at 0.5 and the
        // rest is shared.
        let right = split(&l, 3, 4, SplitDirection::Right, true);
        assert_flexes(&right, 100, &[0.5, 1.0 / 6.0, 1.0 / 6.0, 1.0 / 6.0]);

        // Splitting the pane left of the divider shares its side only.
        let left = split(&l, 1, 4, SplitDirection::Right, true);
        assert_flexes(&left, 100, &[0.25, 0.25, 0.25, 0.25]);
        assert!(l.set_boundary(100, 0, 0.6));
        let left = split(&l, 1, 4, SplitDirection::Right, true);
        assert_flexes(&left, 100, &[0.3, 0.3, 0.2, 0.2]);

        // `Split left` of the pane right of the divider stays on that side.
        let before_two = split(&l, 2, 4, SplitDirection::Left, true);
        assert_flexes(&before_two, 100, &[0.6, 0.4 / 3.0, 0.4 / 3.0, 0.4 / 3.0]);
    }

    #[test]
    fn closing_keeps_dragged_dividers_and_equalises_between_them() {
        let l = split(&row(), 3, 4, SplitDirection::Right, true);
        let mut l = l;
        assert!(l.set_boundary(100, 0, 0.4)); // [.4 | .1 | .25 | .25]
        assert_flexes(&close(&l, 4, true), 100, &[0.4, 0.3, 0.3]);
        // Closing the pane beside the divider keeps the divider.
        assert_flexes(&close(&l, 2, true), 100, &[0.4, 0.3, 0.3]);
        // Nothing left on one side: the divider is gone.
        assert_flexes(&close(&l, 1, true), 100, &[1.0 / 3.0; 3]);
        // Two dragged dividers around a closed pane meet halfway.
        assert!(l.set_boundary(100, 1, 0.6)); // [.4 | .2 | .15 | .25]
        assert_flexes(&close(&l, 2, true), 100, &[0.5, 0.25, 0.25]);
    }

    #[test]
    fn dragged_dividers_survive_nesting_and_collapsing() {
        let mut l = row();
        assert!(l.set_boundary(100, 0, 0.5));
        let nested = split(&l, 2, 4, SplitDirection::Down, true);
        // Pane 2 became a column; the row keeps the divider.
        assert_flexes(&nested, 100, &[0.5, 0.25, 0.25]);
        assert_flexes(&nested, 204, &[0.5, 0.5]);
        assert_flexes(&close(&nested, 4, true), 100, &[0.5, 0.25, 0.25]);
        assert_flexes(&close(&nested, 3, true), 100, &[0.5, 0.5]);
    }

    #[test]
    fn reset_sizes_releases_dragged_dividers() {
        let mut l = row();
        assert!(l.set_boundary(100, 0, 0.6));
        assert!(l.reset_sizes());
        let l = split(&l, 3, 4, SplitDirection::Right, true);
        assert_flexes(&l, 100, &[0.25; 4]);
    }

    #[test]
    fn without_balancing_the_operation_result_is_untouched() {
        let mut l = row();
        assert!(l.set_boundary(100, 0, 0.5));
        // Closing keeps ratios (and the pin, for when balancing is enabled).
        let closed = close(&l, 3, false);
        assert_flexes(&closed, 100, &[0.75, 0.25]);
        let reopened = split(&closed, 2, 4, SplitDirection::Right, true);
        assert_flexes(&reopened, 100, &[0.75, 0.125, 0.125]);
        // Opening equalises the axis, which discards the pin for good.
        let opened = split(&l, 3, 4, SplitDirection::Right, false);
        assert_flexes(&opened, 100, &[0.25; 4]);
        assert_flexes(&close(&opened, 4, true), 100, &[1.0 / 3.0; 3]);
    }

    #[test]
    fn a_rebuilt_uneven_axis_counts_as_dragged() {
        let members = vec![Member::Pane(1), Member::Pane(2), Member::Pane(3)];
        let axis = PaneAxis::with_flexes(100, SplitAxis::Horizontal, members, vec![0.5, 0.3, 0.2]);
        let mut l = WorkspaceLayout::new(1);
        l.group.root = Some(Member::Axis(axis));
        let opened = split(&l, 3, 4, SplitDirection::Right, true);
        assert_flexes(&opened, 100, &[0.5, 0.3, 0.1, 0.1]);
    }
}
