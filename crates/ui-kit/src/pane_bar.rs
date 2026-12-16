// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane chrome: the generic [`pane_bar`] header and the [`pane_frame`] around a
//! pane (ADR 0002).
//!
//! This module knows nothing about tabs, terminals or editors. The workspace
//! owns tiling, focus, zoom and drag-and-drop; it composes these two pieces per
//! pane and wires the callbacks.
//!
//! ```ignore
//! let bar = pane_bar("bar-3", c, TabIcon("tabs/terminal.svg"), "zsh")
//!     .layout(style)
//!     .active(focused)
//!     .trailing(cwd_label)
//!     .contribution(contribution)
//!     .drag_handle(|handle| handle.on_drag(DraggedPane { .. }, ghost))
//!     .window_drag(drag_region)       // only for panes at the window top
//!     .close(PaneAction::new("Close pane").on_click(..))
//!     .render();
//! let pane = pane_frame("pane-3", c, style, focused, surface).child(bar).child(body);
//! ```
//!
//! The icon-and-title pill is the pane's drag handle; the free space of the bar
//! moves the window where the pane touches the window top. Buttons swallow
//! mouse-down so pressing one never starts a drag. The split, zoom and close
//! actions show on the focused bar and on hover; contributed entries always.

use std::rc::Rc;

use gpui::{
    div, linear_color_stop, linear_gradient, prelude::FluentBuilder, px, relative, AnyElement, App,
    Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::button::{button, button_disabled, ButtonSize, ButtonVariant};
use crate::density::Density;
use crate::icon::IconName;
use crate::icon_button::{icon_button_builder, IconButtonShape};
use crate::palette::Palette;
use crate::pane_header::{HeaderAction, HeaderContribution, HeaderFace, HeaderItem};
use crate::tab_icon::{tab_icon, TabIcon};
use crate::Tooltip;

/// The gap between panes in the comfortable layout, in logical pixels before
/// density scaling.
pub const PANE_GAP: f32 = 8.0;

/// The `appearance.paneLayout` choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaneLayoutStyle {
    /// Floating, rounded panes separated by [`PANE_GAP`].
    #[default]
    Comfortable,
    /// Flush panes without rounding or gap; dividers belong to the tiling
    /// container's resize handles.
    Compact,
}

impl PaneLayoutStyle {
    /// The gap between neighbouring panes: [`PANE_GAP`] scaled by density when
    /// comfortable, zero when compact.
    pub fn gap(self, c: &Palette) -> Pixels {
        match self {
            Self::Comfortable => c.space(PANE_GAP),
            Self::Compact => px(0.0),
        }
    }

    /// Whether panes draw their own rounded, ringed frame.
    pub fn is_framed(self) -> bool {
        self == Self::Comfortable
    }
}

/// The frame around one pane. Comfortable panes are floating **cards**: a
/// `radius.lg` corner, a 1px `float.pane_border` rim and the `shadows.pane`
/// tier; focusing swaps in the `pane_border_focused` rim and the stronger
/// `shadows.pane_focused` tier.
/// Compact panes are flush. `surface` is the fill of the pane's content, so
/// the bar, the padding around the content and the content read as one
/// material; focus shows in the rim and shadow. The caller sizes the frame and
/// adds the bar and body as children.
pub fn pane_frame(
    id: impl Into<ElementId>,
    c: Palette,
    style: PaneLayoutStyle,
    focused: bool,
    surface: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(surface)
        .when(style.is_framed(), |frame| {
            frame
                .rounded(px(c.radius.lg))
                .border_1()
                .border_color(if focused {
                    c.pane_line_focused
                } else {
                    c.pane_line
                })
                .shadow(c.pane_shadow(focused))
        })
}

/// The window's canvas: the gradient the floating cards sit on. Four stops
/// from `float.canvas_top` to `canvas_bottom` (split 38 % / 32 % / 30 %) and a
/// `canvas_tint` wash over the right 65 %. Place it as the **first** child of
/// the window root; it is absolute and fills its parent. Give the floating
/// chrome (titlebar, statusbar) no fill of its own so it shows through.
pub fn canvas_backdrop(c: Palette) -> Div {
    let band = |height: f32, from: gpui::Hsla, to: gpui::Hsla| {
        div()
            .w_full()
            .h(relative(height))
            .flex_shrink_0()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(from, 0.0),
                linear_color_stop(to, 1.0),
            ))
    };
    let [top, mid, low, bottom] = c.canvas;
    let clear = gpui::Hsla {
        a: 0.0,
        ..c.canvas_tint
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .child(band(0.38, top, mid))
        .child(band(0.32, mid, low))
        .child(div().w_full().flex_1().bg(linear_gradient(
            180.0,
            linear_color_stop(low, 0.0),
            linear_color_stop(bottom, 1.0),
        )))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .left(relative(0.35))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(clear, 0.0),
                    linear_color_stop(c.canvas_tint, 1.0),
                )),
        )
}

type PaneCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type Decorate = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// One pane-bar action: tooltip, enabled flag and callback.
pub struct PaneAction {
    tooltip: SharedString,
    enabled: bool,
    on_click: Option<PaneCallback>,
}

impl PaneAction {
    /// An enabled action with `tooltip`. Without a callback it renders disabled.
    pub fn new(tooltip: impl Into<SharedString>) -> Self {
        Self {
            tooltip: tooltip.into(),
            enabled: true,
            on_click: None,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    fn is_active(&self) -> bool {
        self.enabled && self.on_click.is_some()
    }
}

/// Tooltip shown on the split actions of a pane that cannot be split.
const CANNOT_SPLIT: &str = "This pane cannot be split";

/// The pane header. Build with [`pane_bar`], finish with [`PaneBar::render`].
pub struct PaneBar {
    id: SharedString,
    c: Palette,
    icon: TabIcon,
    title: SharedString,
    leading: Option<AnyElement>,
    inset_start: Option<AnyElement>,
    inset_end: Option<AnyElement>,
    trailing: Option<AnyElement>,
    contribution: HeaderContribution,
    drag_handle: Option<Decorate>,
    window_drag: Option<Decorate>,
    active: bool,
    layout: PaneLayoutStyle,
    can_split: bool,
    split_horizontal: Option<PaneAction>,
    split_vertical: Option<PaneAction>,
    zoom: Option<PaneAction>,
    zoomed: bool,
    close: Option<PaneAction>,
    double_click: Option<PaneCallback>,
}

/// Start a pane bar with the pane's `icon` and `title`.
pub fn pane_bar(
    id: impl Into<SharedString>,
    c: Palette,
    icon: TabIcon,
    title: impl Into<SharedString>,
) -> PaneBar {
    PaneBar {
        id: id.into(),
        c,
        icon,
        title: title.into(),
        leading: None,
        inset_start: None,
        inset_end: None,
        trailing: None,
        contribution: HeaderContribution::default(),
        drag_handle: None,
        window_drag: None,
        active: false,
        layout: PaneLayoutStyle::Comfortable,
        can_split: true,
        split_horizontal: None,
        split_vertical: None,
        zoom: None,
        zoomed: false,
        close: None,
        double_click: None,
    }
}

impl PaneBar {
    /// Content in front of the icon, e.g. room for floating window controls.
    pub fn inset_start(mut self, content: impl IntoElement) -> Self {
        self.inset_start = Some(content.into_any_element());
        self
    }

    /// Like [`Self::inset_start`], after the actions.
    pub fn inset_end(mut self, content: impl IntoElement) -> Self {
        self.inset_end = Some(content.into_any_element());
        self
    }

    /// A slot between the icon and the title (status dot, dirty marker).
    pub fn leading(mut self, content: impl IntoElement) -> Self {
        self.leading = Some(content.into_any_element());
        self
    }

    /// What features add to this header.
    pub fn contribution(mut self, contribution: HeaderContribution) -> Self {
        self.contribution = contribution;
        self
    }

    /// Make the icon-and-title pill draggable.
    pub fn drag_handle(
        mut self,
        decorate: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static,
    ) -> Self {
        self.drag_handle = Some(Box::new(decorate));
        self
    }

    /// Make the free space of the bar move the window.
    pub fn window_drag(
        mut self,
        decorate: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static,
    ) -> Self {
        self.window_drag = Some(Box::new(decorate));
        self
    }

    /// A muted slot after the title inside the drag pill (path, cwd, host).
    pub fn trailing(mut self, content: impl IntoElement) -> Self {
        self.trailing = Some(content.into_any_element());
        self
    }

    /// Whether this is the focused pane: foreground title.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Round the top corners to sit inside a comfortable [`pane_frame`].
    pub fn layout(mut self, layout: PaneLayoutStyle) -> Self {
        self.layout = layout;
        self
    }

    /// `false` disables both split actions and swaps their tooltip for an
    /// explanation (singleton pane kinds).
    pub fn can_split(mut self, can_split: bool) -> Self {
        self.can_split = can_split;
        self
    }

    /// Split so the new pane sits to the right (side by side).
    pub fn split_horizontal(mut self, action: PaneAction) -> Self {
        self.split_horizontal = Some(action);
        self
    }

    /// Split so the new pane sits below (stacked).
    pub fn split_vertical(mut self, action: PaneAction) -> Self {
        self.split_vertical = Some(action);
        self
    }

    /// The zoom toggle; pair with [`PaneBar::zoomed`] for its pressed state.
    pub fn zoom(mut self, action: PaneAction) -> Self {
        self.zoom = Some(action);
        self
    }

    /// Whether the pane is currently zoomed (selected state, restore glyph).
    pub fn zoomed(mut self, zoomed: bool) -> Self {
        self.zoomed = zoomed;
        self
    }

    pub fn close(mut self, action: PaneAction) -> Self {
        self.close = Some(action);
        self
    }

    /// Double-clicking the bar (not its buttons) calls this, usually zoom.
    pub fn on_double_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.double_click = Some(Rc::new(handler));
        self
    }

    /// The bar element. Keep chaining on it, e.g. `.on_drag(..)`.
    pub fn render(self) -> Stateful<Div> {
        let Self {
            id,
            c,
            icon,
            title,
            leading,
            inset_start,
            inset_end,
            trailing,
            contribution,
            drag_handle,
            window_drag,
            active,
            layout,
            can_split,
            split_horizontal,
            split_vertical,
            zoom,
            zoomed,
            close,
            double_click,
        } = self;

        let density = Density::from_palette(&c);
        let actions = [
            (
                "split-h",
                IconName::SplitRight,
                split_horizontal.map(|a| gate_split(a, can_split)),
                false,
            ),
            (
                "split-v",
                IconName::SplitDown,
                split_vertical.map(|a| gate_split(a, can_split)),
                false,
            ),
            (
                "zoom",
                if zoomed {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                },
                zoom,
                zoomed,
            ),
            ("close", IconName::Close, close, false),
        ];
        let buttons: Vec<AnyElement> = actions
            .into_iter()
            .filter_map(|(key, glyph, action, selected)| {
                action.map(|a| action_button(&id, key, glyph, a, selected, c))
            })
            .collect();

        let group = SharedString::from(format!("{id}-group"));
        let mut bar = div()
            .id(ElementId::from(id.clone()))
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .gap(c.space(6.0))
            .h(density.pane_bar_height())
            .pl(c.space(6.0))
            .pr(c.space(8.0))
            .text_size(c.control_space(12.5))
            .group(group.clone())
            // Framed: the bar is part of the card — no divider, no fill, and
            // the title stays full strength; only the card's rim and shadow
            // (and a dimmer unfocused title) say which pane has focus. Compact
            // panes are flush, so they keep the hairline and hover fill.
            .when(layout.is_framed(), |bar| {
                bar.rounded_t(px((c.radius.lg - 1.0).max(0.0)))
                    .text_color(if active { c.fg } else { c.fg.opacity(0.72) })
            })
            .when(!layout.is_framed(), |bar| {
                bar.border_b_1()
                    .border_color(c.line_subtle)
                    .when(active, |bar| bar.text_color(c.fg))
                    .when(!active, |bar| {
                        bar.text_color(c.muted).hover(|style| style.bg(c.accent))
                    })
            })
            .children(inset_start);

        let HeaderContribution { detail, items } = contribution;
        let handle_group = SharedString::from(format!("{id}-handle"));
        let glyph = div()
            .relative()
            .flex_shrink_0()
            .child(
                div()
                    .when(drag_handle.is_some(), |icon| {
                        icon.group_hover(handle_group.clone(), |style| style.opacity(0.0))
                    })
                    .child(tab_icon(icon, c)),
            )
            .when(drag_handle.is_some(), |glyph| {
                glyph.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.0)
                        .group_hover(handle_group.clone(), |style| style.opacity(1.0))
                        .child(IconName::Move.svg(c.fg).size(c.control_space(14.0))),
                )
            });
        let trailing = trailing.filter(|_| detail.is_none());
        let mut handle = div()
            .id(SharedString::from(format!("{id}-pill")))
            .group(handle_group)
            .flex()
            .items_center()
            .min_w_0()
            .gap(c.space(6.0))
            .px(c.space(6.0))
            .py(c.space(3.0))
            .rounded_full()
            .child(glyph)
            .children(leading.map(|leading| div().flex_shrink_0().child(leading)))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(c.space(180.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(active || layout.is_framed(), |title| {
                        title.font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(title),
            )
            .children(trailing);
        if let Some(decorate) = drag_handle {
            handle = decorate(handle.cursor_grab().hover(|style| style.bg(c.accent)));
        }
        bar = bar.child(handle);
        if let Some(detail) = detail {
            bar = bar.child(
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(detail),
            );
        }

        let mut space = div()
            .id(SharedString::from(format!("{id}-space")))
            .flex_1()
            .min_w(c.space(24.0))
            .h_full();
        if let Some(decorate) = window_drag {
            space = decorate(space);
        }
        bar = bar.child(space);

        let contributed = !items.is_empty();
        if contributed {
            let row = div()
                .id(SharedString::from(format!("{id}-items")))
                .flex()
                .min_w_0()
                .overflow_x_scroll()
                .items_center()
                .gap(c.space(2.0))
                // A press on a status or a disabled button is not a press on
                // the bar.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(items.into_iter().map(|item| {
                    match item {
                        HeaderItem::Action(action) => header_button(&id, action, c),
                        HeaderItem::Status(status) => div()
                            .flex_shrink_0()
                            .px(c.space(4.0))
                            .text_color(c.muted)
                            .child(status)
                            .into_any_element(),
                    }
                }));
            bar = bar.child(row);
        }
        if !buttons.is_empty() {
            let row = div()
                .id(SharedString::from(format!("{id}-pane-actions")))
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(c.space(1.0))
                .when(contributed, |row| {
                    row.border_l_1()
                        .border_color(c.line_subtle)
                        .pl(c.space(4.0))
                })
                // The pane actions appear on the focused bar or while the bar
                // is hovered; they stay in layout so the title never shifts.
                .when(!active, |row| {
                    row.opacity(0.0)
                        .group_hover(group.clone(), |style| style.opacity(1.0))
                })
                .children(buttons);
            bar = bar.child(row);
        }
        bar = bar.children(inset_end);
        if let Some(double_click) = double_click {
            bar = bar.on_click(move |event, window, cx| {
                if event.click_count() > 1 {
                    double_click(window, cx);
                }
            });
        }
        bar
    }
}

fn header_button(bar_id: &SharedString, action: HeaderAction, c: Palette) -> AnyElement {
    let HeaderAction {
        key,
        face,
        tooltip,
        selected,
        disabled,
        opens_menu,
        on_press,
    } = action;
    let id = SharedString::from(format!("{bar_id}-{key}"));
    let element = match face {
        HeaderFace::Icon(icon) => icon_button_builder(id, c, icon)
            .variant(ButtonVariant::Subtle)
            .size(ButtonSize::IconXs)
            .icon_size(15.0)
            .shape(IconButtonShape::Square)
            .selected(selected)
            .disabled(disabled)
            .tooltip(tooltip)
            .render(),
        HeaderFace::Label(label) if disabled => {
            return button_disabled(id, c, ButtonVariant::Subtle, ButtonSize::Xs)
                .flex_shrink_0()
                .child(label)
                .into_any_element();
        }
        HeaderFace::Label(label) => button(id, c, ButtonVariant::Subtle, ButtonSize::Xs)
            .flex_shrink_0()
            .when(selected, |b| b.bg(c.accent))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(label),
    };
    if disabled {
        return element.into_any_element();
    }
    if opens_menu {
        element
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                on_press(event.position, window, cx);
            })
            .into_any_element()
    } else {
        element
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_press(event.position(), window, cx);
            })
            .into_any_element()
    }
}

/// Disable a split action and explain why when the pane cannot be split.
fn gate_split(action: PaneAction, can_split: bool) -> PaneAction {
    if can_split {
        action
    } else {
        PaneAction {
            tooltip: CANNOT_SPLIT.into(),
            enabled: false,
            on_click: action.on_click,
        }
    }
}

fn action_button(
    bar_id: &SharedString,
    key: &str,
    glyph: IconName,
    action: PaneAction,
    selected: bool,
    c: Palette,
) -> AnyElement {
    let enabled = action.is_active();
    let mut button = icon_button_builder(SharedString::from(format!("{bar_id}-{key}")), c, glyph)
        .variant(ButtonVariant::Subtle)
        .size(ButtonSize::IconXs)
        .icon_size(15.0)
        .shape(IconButtonShape::Square)
        .selected(selected)
        .disabled(!enabled)
        .tooltip(action.tooltip);
    if selected && glyph == IconName::Maximize {
        button = button.selected_icon(IconName::Minimize);
    }
    let button = button.render();
    match action.on_click.filter(|_| enabled) {
        Some(on_click) => button
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_click(window, cx);
            })
            .into_any_element(),
        None => button.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_palette;

    #[test]
    fn pane_gap_is_eight_comfortable_and_zero_compact() {
        let mut c = test_palette();
        c.density = 1.0;
        assert_eq!(PaneLayoutStyle::Comfortable.gap(&c), px(8.0));
        assert_eq!(PaneLayoutStyle::Compact.gap(&c), px(0.0));
        c.density = 1.15;
        assert!(PaneLayoutStyle::Comfortable.gap(&c) > px(8.0));
        assert_eq!(PaneLayoutStyle::Compact.gap(&c), px(0.0));
    }

    #[test]
    fn bar_height_follows_density() {
        let mut c = test_palette();
        c.density = 1.0;
        assert_eq!(Density::from_palette(&c).pane_bar_height(), px(32.0));
        c.density = 0.85;
        assert!(Density::from_palette(&c).pane_bar_height() < px(32.0));
    }

    #[test]
    fn disabled_split_swaps_tooltip_and_keeps_callback_inert() {
        let action = PaneAction::new("Split right").on_click(|_, _| {});
        assert!(action.is_active());
        let gated = gate_split(PaneAction::new("Split right").on_click(|_, _| {}), false);
        assert!(!gated.is_active());
        assert_eq!(gated.tooltip.as_ref(), CANNOT_SPLIT);
        let open = gate_split(PaneAction::new("Split right").on_click(|_, _| {}), true);
        assert!(open.is_active());
        assert_eq!(open.tooltip.as_ref(), "Split right");
        // No callback renders disabled even when "enabled".
        assert!(!PaneAction::new("Close").is_active());
    }
}
