// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of a tab's pane tree (R10-002, ADR 0005).
//!
//! The tree is laid out with flex: siblings share `extent - gaps` by their
//! flexes (basis 0, grow = weight), which is exactly the maths of
//! [`crate::tiling::solve`], so logic that needs pixel rectangles (split room,
//! focus moves, divider drag) can re-solve the same tree against the measured
//! pane area. Resize handles sit inside the gap strips. A single pane renders
//! full-bleed without frame or bar; from two panes on every pane gets a
//! [`pane_frame`] and a [`pane_bar`]. Zoom paints only the zoomed pane; the
//! rest of the tree keeps its layout state but is not rendered until zoom ends.

use std::time::Instant;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, AnyElement, AppContext, ClickEvent, Context, DragMoveEvent,
    InteractiveElement, IntoElement, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point,
    Render, SharedString, StatefulInteractiveElement, Styled, Window,
};
use labonair_settings::Settings as _;
use labonair_ui_kit::{
    pane_bar, pane_frame, IconName, MotionExt, MotionLevel, Palette, PaneAction, PaneLayoutStyle,
};

use crate::frame_insets;
use crate::pane::{Member, PaneId, SplitAxis, SplitDirection};
use crate::pane_motion::Placed;
use crate::tiling::{self, PxRect};
use crate::window_corner::ControlsSide;
use crate::{DragGhost, PaneResize, Workspace};

/// Value carried while a pane is dragged by its bar. Wave 3 (drop zones,
/// tab/pane DnD) consumes it; this wave only defines the payload and the drag
/// source.
#[derive(Clone, Debug)]
pub struct DraggedPane {
    pub pane_id: PaneId,
    pub tab_id: u64,
    pub label: SharedString,
    pub icon: IconName,
}

/// Mini-chip drag image (icon and title) for [`DraggedPane`] and tab drags.
pub struct PaneDragChip {
    label: SharedString,
    icon: IconName,
    palette: Palette,
    tile: Option<labonair_ui_kit::TabTileSpec>,
    /// Where the pointer grabbed the dragged element. GPUI places the drag
    /// image at the grab origin, so the chip is shifted by this much plus a
    /// small gap to sit just below-right of the pointer.
    grab: Point<Pixels>,
}

impl PaneDragChip {
    pub fn new(label: SharedString, icon: IconName, palette: Palette, grab: Point<Pixels>) -> Self {
        Self {
            label,
            icon,
            palette,
            tile: None,
            grab,
        }
    }

    /// Show a program tile instead of the plain icon.
    pub fn tile(mut self, tile: Option<labonair_ui_kit::TabTileSpec>) -> Self {
        self.tile = tile;
        self
    }
}

/// Gap between the pointer and the drag chip.
const CHIP_OFFSET: f32 = 12.0;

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
            .child(match self.tile {
                Some(tile) => labonair_ui_kit::tab_tile(tile, &c).into_any_element(),
                None => self.icon.svg(c.muted).into_any_element(),
            })
            .child(self.label.clone())
    }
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
    /// `appearance.dimInactivePanes`: darken every pane but the active one.
    dim_inactive: bool,
    /// `appearance.paneHighlightColor`: outline drawn around the active pane.
    highlight: Option<gpui::Hsla>,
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
        let Some(layout) = self.layouts.get(&tab_id).cloned() else {
            return self.render_empty_surface(cx).into_any_element();
        };
        let Some(root) = layout.group.root.clone() else {
            return self.placeholder("Empty tab", cx).into_any_element();
        };
        let (style, metrics) = self.pane_style(cx);
        let c = Palette::from_theme(self.theme.read(cx));
        let area = self.pane_area.clone();
        let probe = canvas(
            move |bounds, _window, _cx| {
                area.set(Some(bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let multi = layout.len() > 1;
        let zoomed = self
            .zoom
            .zoomed(tab_id)
            .filter(|z| layout.group.find_pane(*z));
        let mut fresh = self.fresh_pane;
        if zoomed.is_some() {
            self.pane_motion.remove(&tab_id);
        } else {
            let solved = tiling::solve(&layout.group, self.pane_container_px(), metrics.gap);
            let step = self.pane_motion.entry(tab_id).or_default().step(
                crate::pane_motion::shape(&layout.group),
                &solved.panes,
                metrics.gap,
                Instant::now(),
                &c.motion,
            );
            if c.motion.level == MotionLevel::Full {
                // The transition replaces the single-pane fade-in; clearing it
                // keeps the flex tree from fading the pane in a second time.
                self.fresh_pane = None;
                fresh = None;
            }
            if let Some(placed) = step {
                window.request_animation_frame();
                return self.render_pane_transition(
                    tab_id,
                    placed,
                    probe,
                    c,
                    style,
                    metrics.gap,
                    window,
                    cx,
                );
            }
        }
        if !multi {
            let pane = root.first_leaf();
            let on_pointer = cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                this.pointer_over_pane(tab_id, pane, ev, window, cx);
            });
            let body = self.pane_body(pane, window, cx);
            let body = Self::pane_context(body);
            let body = if self.pane_kind(pane, cx) == crate::pane_kind::PaneKind::Terminal {
                Self::pad_terminal(body.into_any_element(), &c, style, cx)
            } else {
                body.into_any_element()
            };
            if !style.is_framed() {
                let area = div()
                    .relative()
                    .size_full()
                    .on_mouse_move(on_pointer)
                    .child(probe)
                    .child(body);
                return self.with_pane_dnd(area, tab_id, cx).into_any_element();
            }
            // A single pane is a floating card too (no bar: there is nothing
            // to split or zoom yet); its body keeps the same corner inset as
            // the tiled panes so square content stays inside the rounding.
            let inset = px(c.radius.lg * 0.3);
            let card = pane_frame(("pane-frame", pane), c, style, true)
                .size_full()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .p(inset)
                        .child(body),
                );
            let area = div()
                .relative()
                .size_full()
                .on_mouse_move(on_pointer)
                .child(probe)
                .child(card);
            let area = self.with_pane_dnd(area, tab_id, cx);
            return Self::pane_area(style, metrics.gap, Self::tabs_in_sidebar(cx))
                .child(area)
                .into_any_element();
        }

        let ctx = TreeCtx {
            tab_id,
            c,
            style,
            gap: metrics.gap,
            active: layout.active,
            zoomed,
            fresh,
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
        Self::pane_area(style, metrics.gap, Self::tabs_in_sidebar(cx))
            .child(inner)
            .into_any_element()
    }

    /// One frame of a pane open/move/close transition (see
    /// [`crate::pane_motion`]): every element placed absolutely at its
    /// interpolated rectangle, ghosts of closed panes underneath.
    #[allow(clippy::too_many_arguments)]
    fn render_pane_transition(
        &mut self,
        tab_id: u64,
        placed: Vec<Placed>,
        probe: impl IntoElement,
        c: Palette,
        style: PaneLayoutStyle,
        gap: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let origin = self.pane_container_px();
        let ctx = TreeCtx {
            tab_id,
            c,
            style,
            gap,
            active: self.layouts.get(&tab_id).and_then(|l| l.active),
            zoomed: None,
            fresh: None,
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
        Self::pane_area(style, gap, Self::tabs_in_sidebar(cx))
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

    /// Space around a terminal body (`frame_insets::terminal_padding`). The
    /// terminal measures its own (inner) bounds, so the PTY grid and mouse
    /// positions already exclude it.
    fn pad_terminal(
        body: AnyElement,
        c: &Palette,
        style: PaneLayoutStyle,
        cx: &gpui::App,
    ) -> AnyElement {
        let (x, y) = labonair_settings::TerminalSettings::try_get(cx)
            .map_or((-1, -1), |s| (s.padding_x(), s.padding_y()));
        let pad = frame_insets::terminal_padding(style.is_framed(), c.density, x, y);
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
        let body = self.pane_body(pane, window, cx);
        let body = Self::pane_context(body).into_any_element();
        // Comfortable (framed) panes: a small breathing margin around the
        // terminal grid on every side.
        let body = if self.pane_kind(pane, cx) == crate::pane_kind::PaneKind::Terminal {
            Self::pad_terminal(body, &c, ctx.style, cx)
        } else {
            body
        };
        let tab_id = ctx.tab_id;
        let ws = cx.entity();

        let action = |tip: &'static str,
                      run: fn(
            &mut Workspace,
            u64,
            PaneId,
            &mut Window,
            &mut Context<Workspace>,
        )| {
            let ws = ws.clone();
            PaneAction::new(tip).on_click(move |window, app| {
                ws.update(app, |this, cx| run(this, tab_id, pane, window, cx));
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
        .split_horizontal(action("Split right", |this, _, pane, window, cx| {
            this.split_pane_dir(pane, SplitDirection::Right, false, window, cx)
        }))
        .split_vertical(action("Split down", |this, _, pane, window, cx| {
            this.split_pane_dir(pane, SplitDirection::Down, false, window, cx)
        }))
        .zoom(action(
            if is_zoomed {
                "Restore pane"
            } else {
                "Zoom pane"
            },
            |this, tab, pane, window, cx| this.toggle_zoom_of(tab, pane, window, cx),
        ))
        .zoomed(is_zoomed)
        .close(action("Close pane", |this, _, pane, window, cx| {
            this.close_pane_id(pane, window, cx)
        }));
        // The bar in the window-controls corner makes room for them.
        if let Some(layout) = self.layouts.get(&tab_id).filter(|l| l.len() > 1) {
            if let Some(side) = self.corner.map(|corner| corner.side) {
                let target = ctx.zoomed.or_else(|| {
                    layout
                        .group
                        .root
                        .as_ref()
                        .map(|root| crate::window_corner::corner_pane(root, side))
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
        {
            let ws = ws.clone();
            bar = bar.on_double_click(move |window, app| {
                ws.update(app, |this, cx| {
                    this.toggle_zoom_of(tab_id, pane, window, cx)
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
        let bar = bar.render().on_drag(drag, move |drag, grab, _, cx| {
            let chip = PaneDragChip::new(drag.label.clone(), drag.icon, c, grab);
            cx.new(|_| chip)
        });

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

        let frame = pane_frame(("pane-frame", pane), c, ctx.style, focused)
            .size_full()
            // Capture phase: editors and terminals handle (and stop) their own
            // clicks, so a bubble listener here never sees them.
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.focused_pane(tab_id) != pane {
                    this.activate_pane(pane, window, cx);
                }
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                this.pointer_over_pane(tab_id, pane, ev, window, cx);
            }))
            .child(bar)
            .child(body)
            .when(ctx.dim_inactive && !focused, |frame| {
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
            .when_some(ctx.highlight.filter(|_| focused), |frame, color| {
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
            });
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
