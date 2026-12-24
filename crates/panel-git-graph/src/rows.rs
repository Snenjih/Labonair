// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rail segments and commit row elements.

use super::*;

pub(super) fn nav_btn(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    c: GraphColors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button(id, c.palette, ButtonVariant::Subtle, ButtonSize::Xs)
        .child(SharedString::from(label))
        .when(!enabled, |d| {
            d.opacity(labonair_ui_kit::DISABLED_OPACITY)
                .cursor_default()
        })
        .when(enabled, |d| d.on_click(on_click))
}

pub(super) fn center_message(title: &str, body: &str, c: GraphColors) -> Div {
    div()
        .flex()
        .flex_1()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .p(px(16.0))
        .child(
            div()
                .text_size(c.palette.text(13.0))
                .text_color(c.palette.fg)
                .child(SharedString::from(title.to_string())),
        )
        .when(!body.is_empty(), |d| {
            d.child(
                div()
                    .max_w(px(320.0))
                    .text_size(c.palette.text(11.0))
                    .text_color(c.palette.muted)
                    .child(SharedString::from(body.to_string())),
            )
        })
}

/// Reserved rail width for `lane_count` lanes (clamped to [`MAX_VISIBLE_LANES`]).
pub(super) fn rail_width(lane_count: usize) -> f32 {
    let shown = lane_count.clamp(1, MAX_VISIBLE_LANES);
    RAIL_PAD * 2.0 + (shown.saturating_sub(1)) as f32 * LANE_W + DOT
}

pub(super) fn v_seg(x: f32, top: f32, h: f32, col: Hsla) -> Div {
    div()
        .absolute()
        .left(px(x - 1.0))
        .top(px(top))
        .w(px(2.0))
        .h(px(h))
        .bg(col)
}

pub(super) fn h_seg(x0: f32, x1: f32, y: f32, col: Hsla) -> Div {
    let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    div()
        .absolute()
        .left(px(a))
        .top(px(y))
        .w(px((b - a).max(2.0)))
        .h(px(2.0))
        .bg(col)
}

pub(super) fn rail(commit: &LayoutCommit, max_lanes: usize, active: bool, c: GraphColors) -> Div {
    let shown = max_lanes.clamp(1, MAX_VISIBLE_LANES);
    let clamp = |i: usize| i.min(shown - 1);
    let lane_x = |i: usize| RAIL_PAD + clamp(i) as f32 * LANE_W;

    let mut root = div()
        .relative()
        .flex_shrink_0()
        .w(px(rail_width(max_lanes)))
        .h(px(ROW_H));

    for e in &commit.top_edges {
        match *e {
            GraphEdge::Straight { lane, color_index } => {
                let col = lane_color(color_index, &c.charts).opacity(0.85);
                root = root.child(v_seg(lane_x(lane), 0.0, ROW_H / 2.0, col));
            }
            GraphEdge::Merge {
                from_lane,
                to_lane,
                color_index,
            } => {
                let col = lane_color(color_index, &c.charts).opacity(0.85);
                root = root
                    .child(v_seg(lane_x(from_lane), 0.0, 8.0, col))
                    .child(h_seg(lane_x(from_lane), lane_x(to_lane), 8.0, col))
                    .child(v_seg(lane_x(to_lane), 8.0, 8.0, col));
            }
            GraphEdge::Branch { .. } => {}
        }
    }
    for e in &commit.bottom_edges {
        match *e {
            GraphEdge::Straight { lane, color_index } => {
                let col = lane_color(color_index, &c.charts).opacity(0.85);
                root = root.child(v_seg(lane_x(lane), ROW_H / 2.0, ROW_H / 2.0, col));
            }
            GraphEdge::Branch {
                from_lane,
                to_lane,
                color_index,
            } => {
                let col = lane_color(color_index, &c.charts).opacity(0.85);
                root = root
                    .child(v_seg(lane_x(from_lane), 16.0, 8.0, col))
                    .child(h_seg(lane_x(from_lane), lane_x(to_lane), 24.0, col))
                    .child(v_seg(lane_x(to_lane), 24.0, 8.0, col));
            }
            GraphEdge::Merge { .. } => {}
        }
    }

    let nx = lane_x(commit.lane);
    let mut node = div()
        .absolute()
        .left(px(nx - DOT / 2.0))
        .top(px(ROW_H / 2.0 - DOT / 2.0))
        .w(px(DOT))
        .h(px(DOT))
        .rounded(px(999.0))
        .bg(lane_color(commit.color_index, &c.charts));
    if active {
        node = node.border_1().border_color(c.palette.fg);
    }
    root.child(node)
}

pub(super) fn commit_row(
    idx: usize,
    c: GraphColors,
    commit: &LayoutCommit,
    selected: bool,
    max_lanes: usize,
    head: Option<&str>,
    mono: &Font,
) -> Stateful<Div> {
    let info = &commit.info;

    // Quiet ref chips: tinted fill, no outline.
    let badges = info.refs.iter().map(|r| {
        let kind = classify_ref(r);
        let is_head = head == Some(r.as_str());
        let tint = match kind {
            RefKind::Tag => c.palette.info,
            _ => lane_color(commit.color_index, &c.charts),
        };
        let dim = matches!(kind, RefKind::Remote) && !is_head;
        div()
            .flex()
            .items_center()
            .gap(px(3.0))
            .flex_shrink_0()
            .rounded(px(3.0))
            .px(px(5.0))
            .text_size(c.palette.text(10.0))
            .bg(tint.opacity(0.14))
            .text_color(tint)
            .when(dim, |d| d.opacity(0.65))
            .when(is_head, |d| {
                d.child(
                    div()
                        .text_color(c.palette.fg)
                        .child(SharedString::from("HEAD")),
                )
            })
            .child(SharedString::from(r.clone()))
    });

    div()
        .id(("git-graph-row", idx))
        .flex()
        .items_center()
        .gap(px(12.0))
        .h(px(ROW_H))
        .px(px(6.0))
        .when(selected, |d| d.bg(c.palette.selected_fill))
        .when(!selected, |d| {
            d.hover(|s| s.bg(c.palette.accent.opacity(0.5)))
        })
        .cursor_pointer()
        .child(rail(commit, max_lanes, selected, c))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .overflow_hidden()
                .children(badges)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(c.palette.text(12.0))
                        .text_color(c.palette.fg)
                        .when(selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .child(SharedString::from(info.subject.clone())),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(120.0))
                .truncate()
                .text_size(c.palette.text(11.0))
                .text_color(c.palette.muted)
                .child(SharedString::from(info.author_name.clone())),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(84.0))
                .text_size(c.palette.text(11.0))
                .text_color(c.palette.muted)
                .child(SharedString::from(format_commit_date(info.timestamp))),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(56.0))
                .font(mono.clone())
                .text_size(c.palette.text(10.5))
                .text_color(c.palette.muted.opacity(0.7))
                .child(SharedString::from(info.short_hash.clone())),
        )
}
