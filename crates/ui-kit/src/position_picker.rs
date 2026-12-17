// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! One tile holding a grid of sub-buttons, for choosing a position: toast
//! anchors, panel placement, corners and similar spatial choices.
//!
//! The grid is described row by row; `None` leaves a cell empty, so any
//! arrangement is expressible. The owner keeps the selected key. The tile is a
//! single tab stop: arrow keys move the selection spatially, skipping empty
//! cells and wrapping within the row or column.
//!
//! ```ignore
//! position_picker("anchor", c, current_key)
//!     .row([Some(position_slot("topLeft", "Top left")), None, Some(position_slot("topRight", "Top right"))])
//!     .row([None, Some(position_slot("bottomCenter", "Bottom center")), None])
//!     .on_select(cx.listener(|this, key: &SharedString, _, cx| this.set_anchor(key, cx)))
//! ```

use std::rc::Rc;

use gpui::{
    div, prelude::FluentBuilder, px, App, ClickEvent, ElementId, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::tooltip::Tooltip;

use crate::icon::IconName;
use crate::palette::Palette;
use crate::DISABLED_OPACITY;

/// One sub-button: a stable `key` and a `label` shown as its tooltip.
pub struct PositionSlot {
    key: SharedString,
    label: SharedString,
}

pub fn position_slot(key: impl Into<SharedString>, label: impl Into<SharedString>) -> PositionSlot {
    PositionSlot {
        key: key.into(),
        label: label.into(),
    }
}

type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// A tile of [`PositionSlot`]s acting as one radio group. Build with
/// [`position_picker`].
pub struct PositionPicker {
    id: SharedString,
    c: Palette,
    selected: SharedString,
    rows: Vec<Vec<Option<PositionSlot>>>,
    disabled: bool,
    on_select: Option<SelectHandler>,
}

/// Start a picker whose selected sub-button is `selected` (a slot key).
pub fn position_picker(
    id: impl Into<SharedString>,
    c: Palette,
    selected: impl Into<SharedString>,
) -> PositionPicker {
    PositionPicker {
        id: id.into(),
        c,
        selected: selected.into(),
        rows: Vec::new(),
        disabled: false,
        on_select: None,
    }
}

impl PositionPicker {
    /// Append one row of cells, left to right.
    pub fn row(mut self, cells: impl IntoIterator<Item = Option<PositionSlot>>) -> Self {
        self.rows.push(cells.into_iter().collect());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the chosen slot's key by click or arrow keys.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// The key an arrow key moves to from `selected`. Without a selected cell,
/// any arrow picks the first slot.
fn step_position(
    grid: &[Vec<Option<SharedString>>],
    selected: &str,
    key: &str,
) -> Option<SharedString> {
    let (d_row, d_col): (isize, isize) = match key {
        "left" => (0, -1),
        "right" => (0, 1),
        "up" => (-1, 0),
        "down" => (1, 0),
        _ => return None,
    };
    let Some((row, col)) = grid.iter().enumerate().find_map(|(row, cells)| {
        let col = cells
            .iter()
            .position(|cell| cell.as_ref().is_some_and(|key| key.as_ref() == selected))?;
        Some((row, col))
    }) else {
        return grid.iter().flatten().flatten().next().cloned();
    };
    let len = if d_row == 0 {
        grid[row].len()
    } else {
        grid.len()
    } as isize;
    (1..len).find_map(|step| {
        let r = (row as isize + d_row * step).rem_euclid(grid.len() as isize) as usize;
        let c = if d_col == 0 {
            col
        } else {
            (col as isize + d_col * step).rem_euclid(len) as usize
        };
        grid[r].get(c)?.clone()
    })
}

impl IntoElement for PositionPicker {
    type Element = Stateful<gpui::Div>;

    fn into_element(self) -> Self::Element {
        let Self {
            id,
            c,
            selected,
            rows,
            disabled,
            on_select,
        } = self;
        let grid: Vec<Vec<Option<SharedString>>> = rows
            .iter()
            .map(|cells| {
                cells
                    .iter()
                    .map(|cell| cell.as_ref().map(|slot| slot.key.clone()))
                    .collect()
            })
            .collect();
        let (slot_w, slot_h) = (c.control_space(28.0), c.control_space(14.0));
        let focus_ring = c.ring;
        div()
            .id(ElementId::from(id.clone()))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(c.control_space(26.0))
            .p(c.control_space(5.0))
            .rounded(px(c.radius.lg))
            .border_1()
            .border_color(c.border)
            .bg(c.fg.opacity(0.03))
            .when(disabled, |tile| tile.opacity(DISABLED_OPACITY))
            .children(rows.into_iter().map(|cells| {
                div()
                    .flex()
                    .flex_row()
                    .gap(c.control_space(9.0))
                    .children(cells.into_iter().map(|cell| {
                        let size = div().w(slot_w).h(slot_h);
                        let Some(slot) = cell else {
                            return size.into_any_element();
                        };
                        let on = slot.key == selected;
                        let click = on_select.clone().filter(|_| !disabled);
                        let key = slot.key.clone();
                        let label = slot.label;
                        size.id(SharedString::from(format!("{id}-{}", slot.key)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(if on { c.primary } else { c.fg.opacity(0.06) })
                            .when(on, |pill| {
                                pill.child(
                                    IconName::Check
                                        .svg(c.primary_fg)
                                        .size(c.control_space(10.0)),
                                )
                            })
                            .tooltip(move |window, cx| {
                                Tooltip::new(label.clone()).build(window, cx)
                            })
                            .when_some(click, |pill, handler| {
                                pill.cursor_pointer()
                                    .when(!on, |pill| {
                                        pill.hover(move |style| style.bg(c.fg.opacity(0.13)))
                                    })
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        handler(&key, window, cx)
                                    })
                            })
                            .into_any_element()
                    }))
            }))
            .when(!disabled, |tile| {
                tile.tab_index(0)
                    .focus(move |style| style.border_color(focus_ring))
                    .when_some(on_select, |tile, handler| {
                        tile.on_key_down(move |event, window, cx| {
                            let key = event.keystroke.key.as_str();
                            let Some(next) = step_position(&grid, &selected, key) else {
                                return;
                            };
                            handler(&next, window, cx);
                            cx.stop_propagation();
                        })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: &[&[Option<&'static str>]]) -> Vec<Vec<Option<SharedString>>> {
        rows.iter()
            .map(|cells| cells.iter().map(|cell| cell.map(Into::into)).collect())
            .collect()
    }

    fn step(g: &[Vec<Option<SharedString>>], from: &str, key: &str) -> Option<String> {
        step_position(g, from, key).map(|k| k.to_string())
    }

    #[test]
    fn arrows_move_spatially_and_wrap() {
        let g = grid(&[
            &[Some("tl"), Some("tc"), Some("tr")],
            &[Some("bl"), Some("bc"), Some("br")],
        ]);
        assert_eq!(step(&g, "tl", "right").as_deref(), Some("tc"));
        assert_eq!(step(&g, "tl", "left").as_deref(), Some("tr"));
        assert_eq!(step(&g, "tc", "down").as_deref(), Some("bc"));
        assert_eq!(step(&g, "tc", "up").as_deref(), Some("bc"));
        assert_eq!(step(&g, "tc", "tab"), None);
    }

    #[test]
    fn arrows_skip_empty_cells() {
        let g = grid(&[
            &[Some("a"), None, Some("b")],
            &[None, Some("c"), None],
            &[Some("d"), None, None],
        ]);
        assert_eq!(step(&g, "a", "right").as_deref(), Some("b"));
        assert_eq!(step(&g, "a", "down").as_deref(), Some("d"));
        assert_eq!(step(&g, "c", "right"), None);
        assert_eq!(step(&g, "c", "down"), None);
    }

    #[test]
    fn an_unknown_selection_enters_at_the_first_slot() {
        let g = grid(&[&[None, Some("a")], &[Some("b"), None]]);
        assert_eq!(step(&g, "gone", "down").as_deref(), Some("a"));
        assert_eq!(step(&[], "gone", "down"), None);
    }
}
