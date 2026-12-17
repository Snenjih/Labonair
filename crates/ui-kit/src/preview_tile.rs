// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Radio-style preview tiles: a mini-window mock drawn from theme
//! colours above a label, used for colour scheme, interface style, pane layout
//! and theme pickers.
//!
//! Tiles are always presented as a [`preview_tile_group`]: one selected key, an
//! `on_select` callback, and arrow-key navigation between tiles (Left/Up =
//! previous, Right/Down = next, wrapping; Enter/Space activate). The owner keeps
//! the selected value.
//!
//! ```ignore
//! preview_tile_group("scheme", c, current_key)
//!     .tile(preview_tile("auto", "Auto", PreviewKind::ColorScheme(ColorSchemeChoice::Auto)))
//!     .tile(preview_tile("light", "Light", PreviewKind::ColorScheme(ColorSchemeChoice::Light)))
//!     .tile(preview_tile("dark", "Dark", PreviewKind::ColorScheme(ColorSchemeChoice::Dark)))
//!     .on_select(cx.listener(|this, key: &SharedString, _, cx| this.set_scheme(key, cx)))
//! ```
//!
//! The selected tile has a 2px `primary` ring and a bold label. The ring is a
//! constant 2px border (transparent when idle), so selecting never shifts
//! layout. An unselected keyboard-focused tile shows the focus ring colour;
//! selecting it removes that focus fill.

use std::rc::Rc;

use gpui::{
    div, img, prelude::FluentBuilder, px, relative, App, ClickEvent, Div, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_theme_tokens::Theme;

use crate::palette::Palette;
use crate::pane_bar::PaneLayoutStyle;
use crate::segmented::adjacent_segment_index;
use crate::DISABLED_OPACITY;

/// Narrowest comfortable tile width before density scaling: tiles share the
/// row, grow up to [`MOCK_MAX_WIDTH`] and wrap only below this.
const MOCK_MIN_WIDTH: f32 = 72.0;
/// Widest a tile grows, before density scaling.
const MOCK_MAX_WIDTH: f32 = 160.0;
/// Mock height, before density scaling.
const MOCK_HEIGHT: f32 = 72.0;

/// Which colour scheme a [`PreviewKind::ColorScheme`] tile stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSchemeChoice {
    /// Half light, half dark: follows the system.
    Auto,
    Light,
    Dark,
}

/// Which surface material a [`PreviewKind::InterfaceStyle`] tile stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterfaceStyleChoice {
    /// Opaque surfaces.
    Classic,
    /// Translucent surfaces over the window blur.
    Glassy,
}

/// Where a [`PreviewKind::TabsLocation`] tile draws the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsLocationChoice {
    /// A row of tabs in the titlebar.
    Titlebar,
    /// A column of tabs in the sidebar, no titlebar.
    Sidebar,
}

/// How long the session server lives, for a [`PreviewKind::ServerLifetime`] tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerLifetimeChoice {
    /// The server is part of the app window and stops with it.
    TiedToApp,
    /// The server is a separate, longer-lived process.
    Detached,
}

/// A toast anchor represented by a [`PreviewKind::ToastPosition`] tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastPositionChoice {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Transient delivery mode represented by a [`PreviewKind::NotificationDelivery`] tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationDeliveryChoice {
    InApp,
    System,
}

/// What a tile's mini-window depicts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    ColorScheme(ColorSchemeChoice),
    InterfaceStyle(InterfaceStyleChoice),
    PaneLayout(PaneLayoutStyle),
    TabsLocation(TabsLocationChoice),
    ServerLifetime(ServerLifetimeChoice),
    ToastPosition(ToastPositionChoice),
    NotificationDelivery(NotificationDeliveryChoice),
    /// A theme family: left half its light variant, right half its dark one.
    /// Supply both with [`PreviewTile::colors`].
    Theme,
}

/// The handful of colours a mini-window mock is drawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileMock {
    pub bg: Hsla,
    pub chrome: Hsla,
    pub sidebar: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub accent: Hsla,
}

impl TileMock {
    /// The mock of the active theme.
    pub fn from_palette(c: &Palette) -> Self {
        Self {
            bg: c.bg,
            chrome: c.toolbar_bg,
            sidebar: c.sidebar,
            fg: c.fg,
            muted: c.muted,
            line: c.line_subtle,
            accent: c.primary,
        }
    }

    /// The mock of any theme (for example a registry variant, or the built-in
    /// light and dark themes for colour-scheme tiles).
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            bg: theme.core.background,
            chrome: theme.surface.toolbar,
            sidebar: theme.sidebar.background,
            fg: theme.core.foreground,
            muted: theme.core.muted_foreground,
            line: theme.border.subtle,
            accent: theme.core.primary,
        }
    }
}

/// One tile: a stable `key`, a visible `label` and what it depicts.
pub struct PreviewTile {
    key: SharedString,
    label: SharedString,
    kind: PreviewKind,
    colors: Option<(TileMock, TileMock)>,
    disabled_reason: Option<&'static str>,
}

/// Describe a tile. It is rendered by a [`PreviewTileGroup`].
pub fn preview_tile(
    key: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: PreviewKind,
) -> PreviewTile {
    PreviewTile {
        key: key.into(),
        label: label.into(),
        kind,
        colors: None,
        disabled_reason: None,
    }
}

impl PreviewTile {
    /// The light and dark mock colours. Required for [`PreviewKind::Theme`];
    /// optional for the colour-scheme kinds (default: the built-in themes).
    /// Other kinds draw from the active palette.
    pub fn colors(mut self, light: TileMock, dark: TileMock) -> Self {
        self.colors = Some((light, dark));
        self
    }

    /// Make this tile inert and display a short availability explanation.
    pub fn disabled_with_reason(mut self, reason: &'static str) -> Self {
        self.disabled_reason = Some(reason);
        self
    }
}

type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type ContextHandler = Rc<dyn Fn(&SharedString, gpui::Point<Pixels>, &mut Window, &mut App)>;

/// A row of [`PreviewTile`]s acting as one radio group.
pub struct PreviewTileGroup {
    id: SharedString,
    c: Palette,
    selected: SharedString,
    tiles: Vec<PreviewTile>,
    disabled: bool,
    on_select: Option<SelectHandler>,
    on_context_menu: Option<ContextHandler>,
    row: bool,
    columns: Option<usize>,
}

/// Start a tile group whose selected tile is `selected` (a tile key).
pub fn preview_tile_group(
    id: impl Into<SharedString>,
    c: Palette,
    selected: impl Into<SharedString>,
) -> PreviewTileGroup {
    PreviewTileGroup {
        id: id.into(),
        c,
        selected: selected.into(),
        tiles: Vec::new(),
        disabled: false,
        on_select: None,
        on_context_menu: None,
        row: false,
        columns: None,
    }
}

impl PreviewTileGroup {
    pub fn tile(mut self, tile: PreviewTile) -> Self {
        self.tiles.push(tile);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// One non-wrapping row of fixed-width tiles, for a horizontally
    /// scrolling container supplied by the caller.
    pub fn row(mut self) -> Self {
        self.row = true;
        self
    }

    /// Wrap tiles into a stable number of columns.
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = (columns > 0).then_some(columns);
        self
    }

    /// Called with a tile's key and the pointer position on right-click.
    pub fn on_context_menu(
        mut self,
        handler: impl Fn(&SharedString, gpui::Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(handler));
        self
    }

    /// Called with the chosen tile's key by click, Enter/Space or arrow keys.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// The key of the selected tile, or `None` when it matches no tile.
    pub fn selection(&self) -> Option<&SharedString> {
        selected_index(self.tiles.iter().map(|t| &t.key), &self.selected)
            .map(|index| &self.tiles[index].key)
    }
}

/// Index of `selected` among `keys`.
pub fn selected_index<'a>(
    keys: impl IntoIterator<Item = &'a SharedString>,
    selected: &str,
) -> Option<usize> {
    keys.into_iter().position(|key| key.as_ref() == selected)
}

/// The tile an arrow key moves to from `index` among `len` tiles (wrapping).
/// Left/Up step back, Right/Down step forward; other keys do nothing.
pub fn step_selection(index: usize, len: usize, key: &str) -> Option<usize> {
    let forward = match key {
        "right" | "down" => true,
        "left" | "up" => false,
        _ => return None,
    };
    adjacent_segment_index(index, len, forward)
}

impl IntoElement for PreviewTileGroup {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        let Self {
            id,
            c,
            selected,
            tiles,
            disabled,
            on_select,
            on_context_menu,
            row,
            columns,
        } = self;
        let keys: Vec<SharedString> = tiles
            .iter()
            .filter(|tile| !disabled && tile.disabled_reason.is_none())
            .map(|tile| tile.key.clone())
            .collect();
        div()
            .flex()
            .flex_row()
            .when(!row, |group| group.flex_wrap().w_full().min_w_0())
            .when(row, |group| group.flex_nowrap().flex_none())
            .gap(c.space(12.0))
            .when(disabled, |group| group.opacity(DISABLED_OPACITY))
            .children(tiles.into_iter().map(|tile| {
                let on = tile.key == selected;
                let tile_disabled = disabled || tile.disabled_reason.is_some();
                let disabled_reason = tile.disabled_reason;
                let click = on_select.clone();
                let keyed = on_select.clone();
                let click_key = tile.key.clone();
                let key_for_nav = tile.key.clone();
                let context_key = tile.key.clone();
                let context = on_context_menu.clone();
                let keys = keys.clone();
                let (light, dark) = tile_colors(&tile, &c);
                let focus_ring = c.ring;
                let label = div()
                    .max_w_full()
                    .text_center()
                    .text_size(c.control_space(12.0))
                    .text_color(if on { c.fg } else { c.muted })
                    .when(on, |label| label.font_weight(FontWeight::BOLD))
                    .child(tile.label);
                let label = if let Some(reason) = disabled_reason {
                    label.child(
                        div()
                            .text_size(c.control_space(10.0))
                            .text_color(c.muted)
                            .child(reason),
                    )
                } else {
                    label
                };
                div()
                    .id(SharedString::from(format!("{id}-{}", tile.key)))
                    .rounded(px(c.radius.lg))
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(!row && columns.is_none(), |tile| {
                        tile.flex_grow()
                            .flex_shrink()
                            .flex_basis(c.space(MOCK_MIN_WIDTH))
                            .min_w_0()
                            .max_w(c.space(MOCK_MAX_WIDTH))
                    })
                    .when_some(columns, |tile, columns| {
                        tile.flex_basis(relative(0.9 / columns as f32))
                            .flex_grow()
                            .flex_shrink()
                            .min_w_0()
                    })
                    .when(row, |tile| tile.flex_none().w(c.space(MOCK_MAX_WIDTH)))
                    .when(tile_disabled, |tile| tile.opacity(DISABLED_OPACITY))
                    .gap(c.space(6.0))
                    .child(
                        div()
                            .w_full()
                            .p(px(2.0))
                            .border_2()
                            .rounded(px(c.radius.lg))
                            .border_color(if on {
                                c.primary
                            } else {
                                gpui::transparent_black()
                            })
                            .child(mock(&c, tile.kind, light, dark)),
                    )
                    .child(label)
                    .when_some(context, move |tile, handler| {
                        tile.on_mouse_down(gpui::MouseButton::Right, move |event, window, cx| {
                            handler(&context_key, event.position, window, cx)
                        })
                    })
                    .when(!tile_disabled, move |tile| {
                        tile.cursor_pointer()
                            .tab_index(0)
                            .when(!on, |tile| {
                                tile.focus(move |style| style.bg(focus_ring.opacity(0.12)))
                            })
                            .when_some(click, move |tile, handler| {
                                tile.on_click(move |_: &ClickEvent, window, cx| {
                                    handler(&click_key, window, cx)
                                })
                            })
                            .on_key_down(move |event, window, cx| {
                                let key = event.keystroke.key.as_str();
                                if matches!(key, "enter" | "space") {
                                    if let Some(handler) = &keyed {
                                        handler(&key_for_nav, window, cx);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                let Some(index) = keys.iter().position(|key| key == &key_for_nav)
                                else {
                                    return;
                                };
                                let Some(next) = step_selection(index, keys.len(), key) else {
                                    return;
                                };
                                if let Some(handler) = &keyed {
                                    handler(&keys[next], window, cx);
                                }
                                if matches!(key, "right" | "down") {
                                    window.focus_next();
                                } else {
                                    window.focus_prev();
                                }
                                cx.stop_propagation();
                            })
                    })
            }))
    }
}

/// The light/dark mock colours of `tile`.
fn tile_colors(tile: &PreviewTile, c: &Palette) -> (TileMock, TileMock) {
    if let Some(colors) = tile.colors {
        return colors;
    }
    match tile.kind {
        PreviewKind::ColorScheme(_) | PreviewKind::Theme => (
            TileMock::from_theme(&Theme::light()),
            TileMock::from_theme(&Theme::dark()),
        ),
        PreviewKind::InterfaceStyle(_)
        | PreviewKind::PaneLayout(_)
        | PreviewKind::TabsLocation(_)
        | PreviewKind::ServerLifetime(_)
        | PreviewKind::ToastPosition(_)
        | PreviewKind::NotificationDelivery(_) => {
            let current = TileMock::from_palette(c);
            (current, current)
        }
    }
}

/// The mini-window for `kind`. It fills the tile's width.
fn mock(c: &Palette, kind: PreviewKind, light: TileMock, dark: TileMock) -> Div {
    let height = c.space(MOCK_HEIGHT);
    let frame = div()
        .relative()
        .flex_shrink_0()
        .w_full()
        .h(height)
        .overflow_hidden()
        .rounded(px(c.radius.md))
        .border_1()
        .border_color(c.line_subtle);
    match kind {
        PreviewKind::ColorScheme(ColorSchemeChoice::Light) => {
            frame.child(window_mock(c, height, light, None, None, None))
        }
        PreviewKind::ColorScheme(ColorSchemeChoice::Dark) => {
            frame.child(window_mock(c, height, dark, None, None, None))
        }
        PreviewKind::ColorScheme(ColorSchemeChoice::Auto) | PreviewKind::Theme => {
            split_mock(frame, c, height, light, dark)
        }
        PreviewKind::InterfaceStyle(style) => {
            frame.child(window_mock(c, height, light, Some(style), None, None))
        }
        PreviewKind::PaneLayout(layout) => {
            frame.child(window_mock(c, height, light, None, Some(layout), None))
        }
        PreviewKind::TabsLocation(tabs) => {
            frame.child(window_mock(c, height, light, None, None, Some(tabs)))
        }
        PreviewKind::ServerLifetime(choice) => frame.child(server_mock(c, light, choice)),
        PreviewKind::ToastPosition(position) => {
            frame.child(toast_position_mock(c, light, position))
        }
        PreviewKind::NotificationDelivery(delivery) => {
            frame.child(notification_delivery_mock(c, light, delivery))
        }
    }
}

fn toast_position_mock(c: &Palette, colors: TileMock, position: ToastPositionChoice) -> Div {
    let height = c.space(MOCK_HEIGHT);
    let toast = mini_toast(c, colors);
    let mut anchor = div()
        .absolute()
        .left(px(4.0))
        .right(px(4.0))
        .flex()
        .when(
            matches!(
                position,
                ToastPositionChoice::TopLeft
                    | ToastPositionChoice::TopCenter
                    | ToastPositionChoice::TopRight
            ),
            |anchor| anchor.top(px(4.0)),
        )
        .when(
            matches!(
                position,
                ToastPositionChoice::BottomLeft
                    | ToastPositionChoice::BottomCenter
                    | ToastPositionChoice::BottomRight
            ),
            |anchor| anchor.bottom(px(4.0)),
        );
    anchor = match position {
        ToastPositionChoice::TopLeft | ToastPositionChoice::BottomLeft => anchor.justify_start(),
        ToastPositionChoice::TopCenter | ToastPositionChoice::BottomCenter => {
            anchor.justify_center()
        }
        ToastPositionChoice::TopRight | ToastPositionChoice::BottomRight => anchor.justify_end(),
    };
    div()
        .relative()
        .w_full()
        .h(height)
        .child(window_mock(c, height, colors, None, None, None))
        .child(anchor.child(toast))
}

fn notification_delivery_mock(
    c: &Palette,
    colors: TileMock,
    delivery: NotificationDeliveryChoice,
) -> Div {
    let height = c.space(MOCK_HEIGHT);
    let frame = div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .bg(colors.chrome);
    match delivery {
        NotificationDeliveryChoice::InApp => frame
            .child(window_mock(c, height, colors, None, None, None))
            .child(
                div()
                    .absolute()
                    .right(px(4.0))
                    .bottom(px(4.0))
                    .w(relative(0.58))
                    .child(mini_toast(c, colors)),
            ),
        NotificationDeliveryChoice::System => frame.child(
            div()
                .absolute()
                .top(px(5.0))
                .right(px(5.0))
                .w(relative(0.82))
                .flex()
                .items_center()
                .gap(c.space(4.0))
                .p(c.space(5.0))
                .rounded(px(c.radius.sm))
                .border_1()
                .border_color(colors.line)
                .bg(colors.bg)
                .child(
                    div()
                        .size(c.space(10.0))
                        .rounded(px(c.radius.sm))
                        .overflow_hidden()
                        .child(img("brand/labonair.png").size_full()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(c.space(2.0))
                        .child(
                            div()
                                .text_size(c.space(7.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.fg)
                                .child("Labonair"),
                        )
                        .child(
                            div()
                                .text_size(c.space(6.0))
                                .text_color(colors.muted)
                                .child("Notification preview"),
                        ),
                ),
        ),
    }
}

fn mini_toast(c: &Palette, colors: TileMock) -> Div {
    div()
        .flex()
        .items_center()
        .gap(c.space(4.0))
        .w_full()
        .h(c.space(24.0))
        .px(c.space(4.0))
        .rounded(px(c.radius.sm))
        .border_1()
        .border_color(colors.line)
        .bg(colors.bg)
        .child(
            div()
                .size(c.space(7.0))
                .rounded(px(c.radius.sm))
                .overflow_hidden()
                .child(img("brand/labonair.png").size_full()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(c.space(1.0))
                .child(
                    div()
                        .text_size(c.space(5.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.fg)
                        .child("Labonair"),
                )
                .child(
                    div()
                        .text_size(c.space(4.0))
                        .text_color(colors.muted)
                        .child("Agent update"),
                ),
        )
}

/// An app window and the session server: inside the window when the server
/// stops with the app, a separate pill with a live dot when it keeps running.
fn server_mock(c: &Palette, colors: TileMock, choice: ServerLifetimeChoice) -> Div {
    let line = |w: f32, color: Hsla| {
        div()
            .h(c.space(3.0))
            .w(c.space(w))
            .rounded(px(c.radius.sm))
            .bg(color)
    };
    let server = |detached: bool| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(c.space(4.0))
            .h(c.space(12.0))
            .px(c.space(5.0))
            .rounded(px(c.radius.sm))
            .bg(colors.sidebar)
            .border_1()
            .border_color(colors.line)
            .child(div().size(c.space(4.0)).rounded_full().bg(if detached {
                colors.accent
            } else {
                colors.muted
            }))
            .child(line(20.0, colors.muted.opacity(0.6)))
    };
    let window = div()
        .flex()
        .flex_col()
        .gap(c.space(4.0))
        .p(c.space(5.0))
        .rounded(px(c.radius.sm))
        .bg(colors.bg)
        .border_1()
        .border_color(colors.line)
        .child(line(36.0, colors.fg.opacity(0.6)))
        .child(line(26.0, colors.muted.opacity(0.5)))
        .when(choice == ServerLifetimeChoice::TiedToApp, |w| {
            w.child(server(false))
        });
    div()
        .flex()
        .flex_col()
        .justify_center()
        .gap(c.space(4.0))
        .size_full()
        .p(c.space(6.0))
        .bg(colors.chrome)
        .child(window)
        .when(choice == ServerLifetimeChoice::Detached, |m| {
            m.child(server(true))
        })
}

/// Left half `light`, right half `dark`: two clipped columns of the same mock.
fn split_mock(frame: Div, c: &Palette, height: Pixels, light: TileMock, dark: TileMock) -> Div {
    let side = |colors: TileMock, shift: f32| {
        div()
            .relative()
            .w(relative(0.5))
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(shift))
                    .w(relative(2.0))
                    .child(window_mock(c, height, colors, None, None, None)),
            )
    };
    frame
        .flex()
        .flex_row()
        .child(side(light, 0.0))
        .child(side(dark, -1.0))
}

/// A tiny application window: titlebar, sidebar and content, drawn from
/// `colors`. `style` and `layout` vary the material and the pane arrangement.
fn window_mock(
    c: &Palette,
    height: Pixels,
    colors: TileMock,
    style: Option<InterfaceStyleChoice>,
    layout: Option<PaneLayoutStyle>,
    tabs: Option<TabsLocationChoice>,
) -> Div {
    let glassy = style == Some(InterfaceStyleChoice::Glassy);
    // GPUI clips to rectangles, so the mock rounds its own outer corners.
    let corner = px((c.radius.md - 1.0).max(0.0));
    // Glassy surfaces let a tinted backdrop show through.
    let surface = |color: Hsla| if glassy { color.opacity(0.55) } else { color };
    let line = |w: f32, color: Hsla| {
        div()
            .h(c.space(3.0))
            .w(c.space(w))
            .rounded(px(c.radius.sm))
            .bg(color)
    };
    let titlebar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(c.space(3.0))
        .flex_shrink_0()
        .h(c.space(11.0))
        .px(c.space(5.0))
        .rounded_t(corner)
        .bg(surface(colors.chrome))
        .children((0..3).map(|_| {
            div()
                .size(c.space(3.0))
                .rounded_full()
                .bg(colors.muted.opacity(0.7))
        }))
        .when(tabs == Some(TabsLocationChoice::Titlebar), |bar| {
            bar.child(div().w(c.space(4.0)))
                .child(line(18.0, colors.accent))
                .child(line(18.0, colors.muted.opacity(0.5)))
                .child(line(18.0, colors.muted.opacity(0.5)))
        });
    let sidebar = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(c.space(4.0))
        .w(c.space(28.0))
        .p(c.space(5.0))
        .rounded_bl(corner)
        .bg(surface(colors.sidebar))
        .when(tabs == Some(TabsLocationChoice::Sidebar), |bar| {
            // No titlebar: the window controls sit above the tab column.
            bar.rounded_tl(corner)
                .child(div().flex().gap(c.space(3.0)).children((0..3).map(|_| {
                    div()
                        .size(c.space(3.0))
                        .rounded_full()
                        .bg(colors.muted.opacity(0.7))
                })))
                .child(line(18.0, colors.accent))
        })
        .child(line(16.0, colors.fg.opacity(0.55)))
        .child(line(12.0, colors.muted.opacity(0.5)))
        .child(line(14.0, colors.muted.opacity(0.5)));
    let content = match layout {
        Some(PaneLayoutStyle::Comfortable) => div()
            .flex()
            .flex_row()
            .flex_1()
            .gap(c.space(3.0))
            .p(c.space(3.0))
            .bg(colors.chrome)
            .children((0..2).map(|_| pane_block(c, colors, true))),
        Some(PaneLayoutStyle::Compact) => div()
            .flex()
            .flex_row()
            .flex_1()
            .bg(colors.bg)
            .child(pane_block(c, colors, false))
            .child(div().w(px(1.0)).h_full().bg(colors.line))
            .child(pane_block(c, colors, false)),
        None => div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(c.space(4.0))
            .p(c.space(6.0))
            .bg(if glassy {
                colors.bg.opacity(0.7)
            } else {
                colors.bg
            })
            .child(line(40.0, colors.fg.opacity(0.7)))
            .child(line(52.0, colors.muted.opacity(0.5)))
            .child(line(34.0, colors.muted.opacity(0.5)))
            .child(
                div()
                    .h(c.space(5.0))
                    .w(c.space(20.0))
                    .rounded(px(c.radius.sm))
                    .bg(colors.accent),
            ),
    };
    div()
        .flex()
        .flex_col()
        .w_full()
        .h(height)
        .rounded(corner)
        .bg(if glassy {
            colors.accent.opacity(0.35)
        } else {
            colors.bg
        })
        .when(tabs != Some(TabsLocationChoice::Sidebar), |window| {
            window.child(titlebar)
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .child(sidebar)
                .child(content.rounded_br(corner)),
        )
}

/// One pane of a layout mock: filled, optionally rounded with a ring.
fn pane_block(c: &Palette, colors: TileMock, framed: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(c.space(3.0))
        .p(c.space(4.0))
        .bg(colors.bg)
        .when(framed, |pane| {
            pane.rounded(px(c.radius.sm))
                .border_1()
                .border_color(colors.line)
        })
        .child(
            div()
                .h(c.space(3.0))
                .w(c.space(22.0))
                .rounded(px(c.radius.sm))
                .bg(colors.fg.opacity(0.6)),
        )
        .child(
            div()
                .h(c.space(3.0))
                .w(c.space(16.0))
                .rounded(px(c.radius.sm))
                .bg(colors.muted.opacity(0.5)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_palette;

    #[test]
    fn selection_model_resolves_the_selected_tile() {
        let c = test_palette();
        let group = preview_tile_group("g", c, "dark")
            .tile(preview_tile(
                "light",
                "Light",
                PreviewKind::ColorScheme(ColorSchemeChoice::Light),
            ))
            .tile(preview_tile(
                "dark",
                "Dark",
                PreviewKind::ColorScheme(ColorSchemeChoice::Dark),
            ));
        assert_eq!(group.selection().map(SharedString::as_ref), Some("dark"));

        // A selection matching no tile reports nothing instead of the first.
        let none = preview_tile_group("g", c, "sepia").tile(preview_tile(
            "light",
            "Light",
            PreviewKind::ColorScheme(ColorSchemeChoice::Light),
        ));
        assert!(none.selection().is_none());

        let keys: Vec<SharedString> = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(selected_index(&keys, "c"), Some(2));
        assert_eq!(selected_index(&keys, "z"), None);
    }

    #[test]
    fn arrow_keys_step_and_wrap_like_a_radio_group() {
        assert_eq!(step_selection(0, 3, "right"), Some(1));
        assert_eq!(step_selection(0, 3, "down"), Some(1));
        assert_eq!(step_selection(2, 3, "right"), Some(0));
        assert_eq!(step_selection(0, 3, "left"), Some(2));
        assert_eq!(step_selection(1, 3, "up"), Some(0));
        assert_eq!(step_selection(0, 3, "tab"), None);
        assert_eq!(step_selection(0, 0, "right"), None);
        assert_eq!(step_selection(5, 3, "right"), None);
    }

    #[test]
    fn mock_colors_come_from_theme_and_palette() {
        let c = test_palette();
        let from_palette = TileMock::from_palette(&c);
        assert_eq!(from_palette.bg, c.bg);
        let (light, dark) = (
            TileMock::from_theme(&Theme::light()),
            TileMock::from_theme(&Theme::dark()),
        );
        assert_ne!(light.bg, dark.bg);
    }
}
