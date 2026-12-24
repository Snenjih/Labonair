// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of a tab's pane tree (ADR 0002).
//!
//! The tree is laid out with flex: siblings share `extent - gaps` by their
//! flexes (basis 0, grow = weight), which is exactly the maths of
//! [`crate::tiling::solve`], so logic that needs pixel rectangles (split room,
//! focus moves, divider drag) can re-solve the same tree against the measured
//! pane area. Resize handles sit inside the gap strips. Every pane, a lone one
//! included, gets a [`pane_frame`] and a [`pane_bar`]; the pane registry
//! supplies the fill and header entries of its kind. Zoom paints only the
//! zoomed pane; the rest of the tree keeps its layout state but is not rendered until zoom ends.

use std::time::Instant;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, AnyElement, AppContext, ClickEvent, Context, DragMoveEvent, Hsla,
    InteractiveElement, IntoElement, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point,
    Render, SharedString, StatefulInteractiveElement, Styled, Window,
};
use labonair_settings::Settings as _;
use labonair_theme::PaneHighlight;
use labonair_ui_kit::{
    pane_bar, pane_frame, MotionExt, MotionLevel, Palette, PaneAction, PaneLayoutStyle, TabIcon,
};

use crate::frame_insets;
use crate::pane::{Member, PaneId, SplitAxis};
use crate::pane_motion::Placed;
use crate::tiling::{self, PxRect};
use crate::window_corner::ControlsSide;
use crate::{DragGhost, PaneResize, Workspace};

/// Value carried while a pane is dragged by the title pill of its bar.
#[derive(Clone, Debug)]
pub struct DraggedPane {
    pub pane_id: PaneId,
    pub tab_id: u64,
    pub label: SharedString,
    pub icon: TabIcon,
}

/// Mini-chip drag image (icon and title) for [`DraggedPane`] and tab drags.
pub struct PaneDragChip {
    label: SharedString,
    icon: TabIcon,
    palette: Palette,
    /// Where the pointer grabbed the dragged element. GPUI places the drag
    /// image at the grab origin, so the chip is shifted by this much plus a
    /// small gap to sit just below-right of the pointer.
    grab: Point<Pixels>,
}

impl PaneDragChip {
    pub fn new(label: SharedString, icon: TabIcon, palette: Palette, grab: Point<Pixels>) -> Self {
        Self {
            label,
            icon,
            palette,
            grab,
        }
    }
}

/// Gap between the pointer and the drag chip.
const CHIP_OFFSET: f32 = 12.0;

fn dispatch_pane_header_action(
    workspace: &mut Workspace,
    pane: PaneId,
    command: labonair_commands_core::CommandId,
    args: serde_json::Value,
    cx: &mut gpui::App,
) {
    crate::pane_actions::dispatch_pane_action(workspace, pane, command, args, cx);
}

impl Render for PaneDragChip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette;
        div()
            .ml(self.grab.x + px(CHIP_OFFSET))
            .mt(self.grab.y + px(CHIP_OFFSET))
            .flex()
            .items_center()
            .gap_1()
            .h(px(24.0))
            .px_2()
            .rounded(px(c.radius.md))
            .bg(c.popover)
            .border_1()
            .border_color(c.line_strong)
            .text_color(c.popover_fg)
            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
            .child(labonair_ui_kit::tab_icon(self.icon, c))
            .child(self.label.clone())
    }
}

/// Palette, layout style and gap a pane transition frame is drawn with.
struct PaneLook {
    c: Palette,
    style: PaneLayoutStyle,
    gap: f32,
}

/// Everything one render pass of the tree needs.
struct TreeCtx {
    tab_id: u64,
    c: Palette,
    style: PaneLayoutStyle,
    gap: f32,
    active: Option<PaneId>,
    zoomed: Option<PaneId>,
    fresh: Option<PaneId>,
    /// More than one pane: zoom, dimming and the highlight have a purpose.
    multi: bool,
    /// `appearance.dimInactivePanes`: darken every pane but the active one.
    dim_inactive: bool,
    /// `appearance.paneHighlight*`: outline drawn around the active pane.
    highlight: Option<PaneHighlight>,
}

/// The outline colour of the active pane, or `None` for no outline.
fn outline_color(highlight: Option<PaneHighlight>, multi: bool, theme: Hsla) -> Option<Hsla> {
    highlight
        .filter(|h| multi || h.single)
        .map(|h| h.color.unwrap_or(theme).opacity(h.opacity))
}

/// A flex child that takes `weight` of the free space (basis 0, no shrink).
fn weighted(mut cell: gpui::Div, weight: f32) -> gpui::Div {
    cell = cell.flex_basis(px(0.0));
    let style = cell.style();
    style.flex_grow = Some(weight.max(0.001) * 1000.0);
    style.flex_shrink = Some(0.0);
    cell
}

impl Workspace {
    /// The content of `tab_id`: its pane tree (or the single pane).
    pub(crate) fn render_pane_area(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_layout(tab_id, cx);
        // A divider drag whose release did not reach the pane area still
        // sends its sizes.
        if self.shared.resize_pending.is_some() && !cx.has_active_drag() {
            cx.defer_in(window, |this, _, cx| this.commit_pending_resize(cx));
        }
        let Some(layout) = self.layouts.get(&tab_id).cloned() else {
            return self.render_empty_surface(cx).into_any_element();
        };
        let Some(root) = layout.group.root.clone() else {
            return self.placeholder("Empty tab", cx).into_any_element();
        };
        let (style, metrics) = self.pane_style(cx);
        let c = Palette::from_theme(self.theme.read(cx));
        let area = self.pane_ui.area.clone();
        let probe = canvas(
            move |bounds, _window, _cx| {
                area.set(Some(bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let zoomed = self
            .pane_ui
            .zoom
            .zoomed(tab_id)
            .filter(|z| layout.group.find_pane(*z));
        let mut fresh = self.pane_ui.fresh_pane;
        if zoomed.is_some() {
            self.pane_ui.motion.remove(&tab_id);
        } else {
            let solved = tiling::solve(&layout.group, self.pane_container_px(), metrics.gap);
            let step = self.pane_ui.motion.entry(tab_id).or_default().step(
                crate::pane_motion::shape(&layout.group),
                &solved.panes,
                metrics.gap,
                Instant::now(),
                &c.motion,
            );
            if c.motion.level == MotionLevel::Full {
                // The transition replaces the single-pane fade-in; clearing it
                // keeps the flex tree from fading the pane in a second time.
                self.pane_ui.fresh_pane = None;
                fresh = None;
            }
            if let Some(placed) = step {
                window.request_animation_frame();
                return self.render_pane_transition(
                    tab_id,
                    placed,
                    probe,
                    PaneLook {
                        c,
                        style,
                        gap: metrics.gap,
                    },
                    window,
                    cx,
                );
            }
        }
        let ctx = TreeCtx {
            tab_id,
            c,
            style,
            gap: metrics.gap,
            active: layout.active,
            zoomed,
            fresh,
            multi: layout.len() > 1,
            dim_inactive: labonair_settings::ThemeSettings::try_get(cx)
                .is_some_and(|settings| settings.dim_inactive_panes()),
            highlight: self.theme.read(cx).metrics().pane_highlight,
        };
        // Culling: while a pane is zoomed the rest of the tree is not rendered
        // (the panes live on in their layout and items, only the elements go).
        let tree = match zoomed {
            Some(_) => None,
            None => Some(self.render_member(&root, &ctx, window, cx)),
        };
        // `occlude` keeps pointer events away from anything painted below.
        let overlay = zoomed.map(|pane| {
            let frame = self.render_pane_frame(pane, &ctx, window, cx);
            div()
                .absolute()
                .inset_0()
                .bg(c.bg)
                .occlude()
                .child(frame)
                .into_any_element()
        });
        let inner = div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(probe)
            .children(tree)
            .children(overlay)
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<PaneResize>, _window, cx| {
                    let drag = ev.drag(cx);
                    this.drag_divider(drag.axis_id, drag.boundary, ev.event.position, cx);
                }),
            );
        let inner = self.with_pane_dnd(inner, tab_id, cx);
        // Comfortable panes float: the whole area keeps a gap margin so the
        // outer frames do not touch the dock or titlebar.
        Self::pane_area(style, metrics.gap, Self::no_titlebar(cx))
            .child(inner)
            .into_any_element()
    }

    /// One frame of a pane open/move/close transition (see
    /// [`crate::pane_motion`]): every element placed absolutely at its
    /// interpolated rectangle, ghosts of closed panes underneath.
    fn render_pane_transition(
        &mut self,
        tab_id: u64,
        placed: Vec<Placed>,
        probe: impl IntoElement,
        look: PaneLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PaneLook { c, style, gap } = look;
        let origin = self.pane_container_px();
        let ctx = TreeCtx {
            tab_id,
            c,
            style,
            gap,
            active: self.layouts.get(&tab_id).and_then(|l| l.active),
            zoomed: None,
            fresh: None,
            multi: self.layouts.get(&tab_id).is_some_and(|l| l.len() > 1),
            dim_inactive: labonair_settings::ThemeSettings::try_get(cx)
                .is_some_and(|settings| settings.dim_inactive_panes()),
            highlight: self.theme.read(cx).metrics().pane_highlight,
        };
        let radius = if style.is_framed() { c.radius.lg } else { 0.0 };
        let slot = |rect: PxRect, opacity: f32| {
            div()
                .absolute()
                .left(px(rect.x - origin.x))
                .top(px(rect.y - origin.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .overflow_hidden()
                .opacity(opacity)
        };
        let mut inner = div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(probe);
        for item in placed {
            inner = inner.child(match item {
                Placed::Ghost { rect, opacity } => slot(rect, opacity).child(
                    div()
                        .size_full()
                        .rounded(px(radius))
                        .bg(c.pane)
                        .border_1()
                        .border_color(c.pane_line),
                ),
                Placed::Pane { id, rect, opacity } => {
                    slot(rect, opacity).child(self.render_pane_frame(id, &ctx, window, cx))
                }
            });
        }
        let inner = self.with_pane_dnd(inner, tab_id, cx);
        Self::pane_area(style, gap, Self::no_titlebar(cx))
            .child(inner)
            .into_any_element()
    }

    /// The padded box around the pane tree (`frame_insets`).
    fn pane_area(style: PaneLayoutStyle, gap: f32, window_top: bool) -> gpui::Div {
        let i = frame_insets::pane_area_insets(style.is_framed(), gap, window_top);
        div()
            .size_full()
            .pl(px(i.left))
            .pr(px(i.right))
            .pt(px(i.top))
            .pb(px(i.bottom))
    }

    /// Space around a pane body (`frame_insets::pane_padding`). A terminal
    /// measures its own (inner) bounds, so the PTY grid and mouse positions
    /// already exclude it.
    fn pad_pane(
        body: AnyElement,
        c: &Palette,
        style: PaneLayoutStyle,
        is_terminal: bool,
        cx: &gpui::App,
    ) -> AnyElement {
        let (x, y) = labonair_settings::ThemeSettings::try_get(cx)
            .map_or((-1, -1), |s| (s.pane_padding_x(), s.pane_padding_y()));
        let pad = frame_insets::pane_padding(style.is_framed() && is_terminal, c.density, x, y);
        if pad == frame_insets::Insets::default() {
            return body;
        }
        div()
            .size_full()
            .pl(px(pad.left))
            .pr(px(pad.right))
            .pt(px(pad.top))
            .pb(px(pad.bottom))
            .child(body)
            .into_any_element()
    }

    /// Divider drag: re-solve the tree against the measured area and turn the
    /// pointer into the boundary fraction (gap- and minimum-size aware).
    fn drag_divider(
        &mut self,
        axis_id: PaneId,
        boundary: usize,
        pointer: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some((tab, _)) = self.active_pane(cx) else {
            return;
        };
        let (_, metrics) = self.pane_style(cx);
        let Some(layout) = self.layouts.get(&tab) else {
            return;
        };
        let solved = tiling::solve(&layout.group, self.pane_container_px(), metrics.gap);
        let Some(geometry) = solved.axis(axis_id) else {
            return;
        };
        let along = match geometry.axis {
            SplitAxis::Horizontal => f32::from(pointer.x),
            SplitAxis::Vertical => f32::from(pointer.y),
        };
        let min_px = metrics.min_along(geometry.axis);
        let Some(fraction) = geometry.boundary_fraction(boundary, along, min_px) else {
            return;
        };
        if let Some(layout) = self.layouts.get_mut(&tab) {
            if layout.set_boundary(axis_id, boundary, fraction) {
                // The tab shows the drag; the server hears of it on release.
                self.shared.resize_pending = Some(tab);
                cx.notify();
            }
        }
    }

    fn render_member(
        &mut self,
        node: &Member,
        ctx: &TreeCtx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            Member::Pane(pane) => self.render_pane_frame(*pane, ctx, window, cx),
            Member::Axis(axis) => {
                let row = axis.axis == SplitAxis::Horizontal;
                let axis_id = axis.id;
                let n = axis.members.len();
                let mut container = div()
                    .flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .when(row, |d| d.flex_row())
                    .when(!row, |d| d.flex_col());
                for (i, member) in axis.members.iter().enumerate() {
                    let child = self.render_member(member, ctx, window, cx);
                    let weight = axis.flexes.get(i).copied().unwrap_or(1.0 / n as f32);
                    container =
                        container.child(weighted(div().min_w_0().min_h_0(), weight).child(child));
                    if i + 1 < n {
                        container = container.child(self.render_handle(axis_id, i, row, ctx, cx));
                    }
                }
                container.into_any_element()
            }
        }
    }

    /// The gap strip between two siblings with a wider invisible hit area.
    fn render_handle(
        &mut self,
        axis_id: PaneId,
        boundary: usize,
        row: bool,
        ctx: &TreeCtx,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ctx.c;
        let gap = ctx.gap.max(1.0);
        let hit = gap + 6.0;
        let line = if ctx.style.is_framed() {
            gpui::transparent_black()
        } else {
            c.line_subtle
        };
        let handle_group = SharedString::from(format!("axis-handle-group-{axis_id}-{boundary}"));
        let hit_area = div()
            .id(SharedString::from(format!(
                "axis-handle-{axis_id}-{boundary}"
            )))
            .absolute()
            .when(row, |d| {
                d.top_0()
                    .bottom_0()
                    .left(px(-(hit - gap) / 2.0))
                    .w(px(hit))
                    .cursor_col_resize()
            })
            .when(!row, |d| {
                d.left_0()
                    .right_0()
                    .top(px(-(hit - gap) / 2.0))
                    .h(px(hit))
                    .cursor_row_resize()
            })
            .flex()
            .items_center()
            .justify_center()
            .group(handle_group.clone())
            // A small grip pill in the middle of the gap while hovered, as
            // the floating layer draws it (not a full-gap tint).
            .child(
                div()
                    .flex_shrink_0()
                    .when(row, |d| d.w(px(3.0)).h(px(36.0)))
                    .when(!row, |d| d.h(px(3.0)).w(px(36.0)))
                    .rounded_full()
                    .bg(c.muted.opacity(0.6))
                    .opacity(0.0)
                    .group_hover(handle_group, |s| s.opacity(1.0)),
            )
            .on_drag(PaneResize { axis_id, boundary }, |_, _, _, cx| {
                cx.new(|_| DragGhost)
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                if ev.click_count() >= 2 {
                    this.reset_axis(axis_id, cx);
                }
            }));
        div()
            .relative()
            .flex_shrink_0()
            .bg(line)
            .when(row, |d| d.w(px(gap)).h_full())
            .when(!row, |d| d.h(px(gap)).w_full())
            .child(hit_area)
            .into_any_element()
    }

    /// One pane: frame, bar and body.
    fn render_pane_frame(
        &mut self,
        pane: PaneId,
        ctx: &TreeCtx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ctx.c;
        let spec = self.pane_spec(pane, cx);
        let focused = ctx.active == Some(pane);
        let is_zoomed = ctx.zoomed == Some(pane);
        let body = self.pane_body(pane, cx);
        let body = Self::pane_context(body).into_any_element();
        // Comfortable (framed) panes: a small breathing margin around the
        // terminal grid on every side.
        let is_terminal = self.pane_kind(pane, cx) == crate::pane_kind::PaneKind::Terminal;
        let body = Self::pad_pane(body, &c, ctx.style, is_terminal, cx);
        let tab_id = ctx.tab_id;
        let ws = cx.entity();
        let header = self.pane_header(pane, spec.kind, window, cx);
        let surface = self.pane_surface(spec.kind, focused, cx);

        let action = |tip: &'static str,
                      command: labonair_commands_core::CommandId,
                      args: serde_json::Value| {
            let ws = ws.clone();
            PaneAction::new(tip).on_click(move |_, app| {
                ws.update(app, |this, cx| {
                    dispatch_pane_header_action(this, pane, command, args.clone(), cx);
                });
            })
        };
        let mut bar = pane_bar(
            SharedString::from(format!("pane-bar-{pane}")),
            c,
            spec.icon,
            spec.title.clone(),
        )
        .active(focused)
        .layout(ctx.style)
        .can_split(spec.kind.can_split())
        .split_horizontal(action(
            "Split right",
            crate::command_ids::PANE_SPLIT_RIGHT,
            serde_json::json!({"focus": true}),
        ))
        .split_vertical(action(
            "Split down",
            crate::command_ids::PANE_SPLIT_DOWN,
            serde_json::json!({"focus": true}),
        ))
        .contribution(header)
        .close(action(
            "Close pane",
            crate::command_ids::PANE_CLOSE,
            serde_json::json!({}),
        ));
        if ctx.multi {
            bar = bar
                .zoom(action(
                    if is_zoomed {
                        "Restore pane"
                    } else {
                        "Zoom pane"
                    },
                    crate::command_ids::PANE_TOGGLE_ZOOM,
                    serde_json::json!({}),
                ))
                .zoomed(is_zoomed);
        }
        // The bar in the window-controls corner makes room for them.
        if let Some(layout) = self.layouts.get(&tab_id) {
            if let Some(side) = self.frame.corner.map(|corner| corner.side) {
                let target = ctx.zoomed.or_else(|| {
                    layout
                        .group
                        .root
                        .as_ref()
                        .and_then(|root| crate::window_corner::corner_pane(root, side))
                });
                if target == Some(pane) {
                    if let Some((side, inset)) = self.corner_bar_inset(cx) {
                        bar = match side {
                            ControlsSide::Left => bar.inset_start(inset),
                            ControlsSide::Right => bar.inset_end(inset),
                        };
                    }
                }
            }
        }
        let at_window_top = is_zoomed
            || self
                .layouts
                .get(&tab_id)
                .and_then(|layout| layout.group.root.as_ref())
                .is_some_and(|root| crate::window_corner::touches_top(root, pane));
        if let Some(drag) = self.window_drag_region(cx).filter(|_| at_window_top) {
            bar = bar.window_drag(move |space| drag(space));
        }
        if ctx.multi {
            let ws = ws.clone();
            bar = bar.on_double_click(move |_, app| {
                ws.update(app, |this, cx| {
                    dispatch_pane_header_action(
                        this,
                        pane,
                        crate::command_ids::PANE_TOGGLE_ZOOM,
                        serde_json::json!({}),
                        cx,
                    )
                });
            });
        }
        if spec.dirty {
            bar = bar.leading(div().size(px(6.0)).rounded_full().bg(c.warning));
        }
        if let Some(trailing) = spec.trailing.clone() {
            bar = bar.trailing(
                div()
                    .truncate()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(c.muted)
                    .child(trailing),
            );
        }
        let drag = DraggedPane {
            pane_id: pane,
            tab_id,
            label: spec.title.clone(),
            icon: spec.icon,
        };
        let bar = bar
            .drag_handle(move |handle| {
                handle.on_drag(drag, move |drag, grab, _, cx| {
                    let chip = PaneDragChip::new(drag.label.clone(), drag.icon, c, grab);
                    cx.new(|_| chip)
                })
            })
            .render();

        // GPUI clips to rectangles, so square content would poke out of the
        // frame's rounded bottom corners; an inset equal to the corner's
        // sagitta keeps it inside (the bar already rounds its top corners).
        let inset = if ctx.style.is_framed() {
            px(c.radius.lg * 0.3)
        } else {
            px(0.0)
        };
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .px(inset)
            .pb(inset)
            .child(body);

        let frame = pane_frame(("pane-frame", pane), c, ctx.style, surface)
            .size_full()
            // Capture phase: editors and terminals handle (and stop) their own
            // clicks, so a bubble listener here never sees them.
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                if this.focused_pane(tab_id) != pane {
                    dispatch_pane_header_action(
                        this,
                        pane,
                        crate::command_ids::PANE_FOCUS,
                        serde_json::json!({}),
                        cx,
                    );
                }
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                this.pointer_over_pane(tab_id, pane, ev, window, cx);
            }))
            .child(bar)
            .child(body)
            .when(ctx.multi && ctx.dim_inactive && !focused, |frame| {
                let radius = if ctx.style.is_framed() {
                    c.radius.lg
                } else {
                    0.0
                };
                frame.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(radius))
                        .bg(c.bg.opacity(0.45)),
                )
            })
            // An overlay, not a border: the outline must not shift the content.
            .when_some(
                outline_color(ctx.highlight, ctx.multi, c.primary).filter(|_| focused),
                |frame, color| {
                    let radius = if ctx.style.is_framed() {
                        c.radius.lg
                    } else {
                        0.0
                    };
                    frame.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(radius))
                            .border_2()
                            .border_color(color),
                    )
                },
            );
        // Only the new pane fades in; fading the split source would blank it
        // for a frame (it is first mounted as a frame here, at opacity 0).
        if ctx.fresh == Some(pane) {
            frame
                .motion_fade_in(("pane-in", pane), c)
                .into_any_element()
        } else {
            frame.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use serde_json::json;

    use super::*;
    use crate::command_test_support::{install, open_terminal, two_panes};
    use crate::test_fixture::Fixture;

    #[test]
    fn a_single_pane_is_outlined_only_on_request() {
        let theme = gpui::red();
        let highlight = |single| {
            Some(PaneHighlight {
                color: None,
                opacity: 0.5,
                single,
            })
        };
        assert_eq!(outline_color(highlight(false), false, theme), None);
        assert_eq!(
            outline_color(highlight(false), true, theme),
            Some(theme.opacity(0.5))
        );
        assert_eq!(
            outline_color(highlight(true), false, theme),
            Some(theme.opacity(0.5))
        );
        assert_eq!(outline_color(None, true, theme), None);
    }

    #[gpui::test]
    fn pane_header_close_dispatches_pane_close(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        open_terminal(&fixture, cx);
        let (tab, pane) = fixture.workspace.read_with(cx, |workspace, cx| {
            let tab = workspace.tabs.read(cx).active_id();
            (tab, workspace.focused_pane(tab))
        });
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_pane_header_action(
                workspace,
                pane,
                crate::command_ids::PANE_CLOSE,
                json!({}),
                cx,
            );
        });
        fixture.wait(cx, "the pane close command", |workspace, cx| {
            workspace.tabs.read(cx).get(tab).is_none()
        });
    }

    #[gpui::test]
    fn pane_menu_zoom_dispatches_pane_toggle_zoom(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        two_panes(&fixture, cx);
        let (tab, pane) = fixture.workspace.read_with(cx, |workspace, cx| {
            let tab = workspace.tabs.read(cx).active_id();
            (tab, workspace.focused_pane(tab))
        });
        fixture.workspace.update(cx, |workspace, cx| {
            dispatch_pane_header_action(
                workspace,
                pane,
                crate::command_ids::PANE_TOGGLE_ZOOM,
                json!({}),
                cx,
            );
        });
        fixture.wait(cx, "the pane zoom command", |workspace, _| {
            workspace.pane_ui.zoom.zoomed(tab) == Some(pane)
        });
    }
}
