// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The card that follows the cursor while rows are dragged between the panes,
//! and the accessors that read the live drag from GPUI.

use super::entries::Entry;
use super::file_drag::drag_sources;
use super::*;
use gpui::{Pixels, Point};

const CARD_W: f32 = 184.0;
const CARD_H: f32 = 34.0;
const STACK_STEP: f32 = 4.0;
const MAX_STACK: usize = 3;
const POINTER_GAP: Point<f32> = Point { x: 14.0, y: 12.0 };

/// The row drag in flight, if any. GPUI clears it on every mouse-up, drop,
/// `stop_active_drag` and window exit, so nothing here can outlive the drag.
pub(super) fn active_row_drag(cx: &App) -> Option<&SftpDrag> {
    cx.active_drag_value::<SftpDrag>()
}

/// Paths of `side` that are currently lifted by the row drag.
pub(super) fn lifted_paths(side: Side, cx: &App) -> std::collections::BTreeSet<String> {
    active_row_drag(cx)
        .filter(|drag| drag.from == side)
        .map(|drag| drag.paths.iter().cloned().collect())
        .unwrap_or_default()
}

/// Side whose rows are being dragged, if any.
pub(super) fn dragging_side(cx: &App) -> Option<Side> {
    active_row_drag(cx).map(|drag| drag.from)
}

/// One stacked card's content.
struct GhostItem {
    name: SharedString,
    glyph: SharedString,
    color_icon: bool,
}

/// Drag preview for one or more rows.
pub(super) struct RowDragGhost {
    items: Vec<GhostItem>,
    total: usize,
    offset: Point<Pixels>,
    palette: Palette,
}

impl RowDragGhost {
    /// Builds the preview for `paths` listed in `entries`; the cursor grabbed
    /// the row at `offset` from its origin.
    pub(super) fn new(
        paths: &[String],
        entries: &[Entry],
        offset: Point<Pixels>,
        store: &ThemeStore,
        palette: Palette,
    ) -> Self {
        let sources = drag_sources(paths, entries);
        let items = sources
            .iter()
            .take(MAX_STACK)
            .map(|source| GhostItem {
                name: source.file_name().to_owned().into(),
                color_icon: store.icon_theme().color_icons,
                glyph: icon_for_path(
                    store.icon_theme(),
                    if source.is_dir {
                        ""
                    } else {
                        source.file_name()
                    },
                    source.is_dir,
                    false,
                ),
            })
            .collect();
        Self {
            items,
            total: sources.len(),
            offset,
            palette,
        }
    }

    fn title(&self) -> SharedString {
        ghost_title(self.total, self.items.first().map(|item| &item.name))
    }
}

fn ghost_title(total: usize, first: Option<&SharedString>) -> SharedString {
    match (total, first) {
        (1, Some(name)) => name.clone(),
        (total, _) => format!("{total} items").into(),
    }
}

impl Render for RowDragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette;
        let layer = |step: usize| {
            let shift = px(STACK_STEP * step as f32);
            div()
                .absolute()
                .left(shift)
                .top(shift)
                .w(px(CARD_W))
                .h(px(CARD_H))
                .rounded_md()
                .bg(c.card)
                .border_1()
                .border_color(c.line_strong)
        };
        let stack = self.items.len().max(1);
        let front = div()
            .relative()
            .w(px(CARD_W))
            .h(px(CARD_H))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .rounded_md()
            .bg(c.card)
            .border_1()
            .border_color(c.primary)
            .shadow(c.popover_shadow())
            .children(self.items.first().map(|item| {
                if item.color_icon {
                    labonair_ui_kit::svg_artwork(item.glyph.clone())
                        .size(px(20.0))
                        .flex_none()
                        .into_any_element()
                } else {
                    gpui::svg()
                        .path(item.glyph.clone())
                        .size(px(20.0))
                        .flex_none()
                        .text_color(c.fg)
                        .into_any_element()
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(c.fg)
                    .child(self.title()),
            )
            .when(self.total > 1, |card| {
                card.child(
                    div()
                        .absolute()
                        .top(px(-8.0))
                        .right(px(-8.0))
                        .min_w(px(20.0))
                        .h(px(20.0))
                        .px_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(c.primary)
                        .text_color(c.primary_fg)
                        .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::from(self.total.to_string())),
                )
            });
        // The drag view is anchored where the grabbed row starts; the padding
        // moves the card to the pointer and keeps it clear of the drop target.
        div()
            .pl(self.offset.x + px(POINTER_GAP.x))
            .pt(self.offset.y + px(POINTER_GAP.y))
            .child(
                div()
                    .relative()
                    .opacity(0.92)
                    .pr(px(STACK_STEP * MAX_STACK as f32))
                    .pb(px(STACK_STEP * MAX_STACK as f32))
                    .children((1..stack).rev().map(layer))
                    .child(front),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_row_shows_its_name_and_many_show_the_count() {
        let name = SharedString::from("a.txt");
        assert_eq!(ghost_title(1, Some(&name)).as_ref(), "a.txt");
        assert_eq!(ghost_title(5, Some(&name)).as_ref(), "5 items");
        assert_eq!(ghost_title(0, None).as_ref(), "0 items");
    }
}
