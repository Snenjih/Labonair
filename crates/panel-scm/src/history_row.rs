// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! One two-line commit row of the History list. Columns drop in a fixed
//! priority as the panel narrows, so nothing is clipped at the dock edge.

use crate::chrome::{action_variant, row_shape, WidthClass};
use crate::git_text::short_relative;
use crate::GitPanelView;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, Entity, InteractiveElement, IntoElement, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use labonair_git::CommitInfo;
use labonair_ui_kit::{icon_button_builder, ButtonSize, IconName, Palette, Tooltip};

/// Per-row state the list passes in next to the commit itself.
#[derive(Clone, Copy)]
pub(crate) struct HistoryRowState {
    pub(crate) selected: bool,
    pub(crate) unpushed: bool,
    pub(crate) width: WidthClass,
}

/// Which optional parts of a row fit at a given panel width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RowParts {
    hash: bool,
    stat: bool,
    refs: bool,
}

fn row_parts(width: WidthClass) -> RowParts {
    RowParts {
        hash: width >= WidthClass::Regular,
        stat: width >= WidthClass::Wide,
        refs: width >= WidthClass::Wide,
    }
}

/// The log runs newest-first from `HEAD`, so the newest `ahead` commits are
/// the ones the upstream does not have yet.
pub(crate) fn is_unpushed(index: usize, ahead: usize) -> bool {
    index < ahead
}

fn initial(author: &str) -> String {
    author
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

pub(crate) fn history_row(
    cm: &CommitInfo,
    index: usize,
    state: HistoryRowState,
    c: Palette,
    view: &Entity<GitPanelView>,
) -> gpui::AnyElement {
    let parts = row_parts(state.width);
    let click_view = view.clone();
    let menu_view = view.clone();

    let avatar = div()
        .flex_none()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c.muted_bg)
        .text_size(c.text(9.0))
        .text_color(c.fg)
        .child(SharedString::from(initial(&cm.author_name)));

    let mut subject_line = div().flex().items_center().gap(px(6.0)).min_w_0().child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(c.text(12.0))
            .text_color(c.sidebar_fg)
            .when(state.selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
            .child(SharedString::from(cm.subject.clone())),
    );
    if state.unpushed {
        let open_view = view.clone();
        subject_line = subject_line.child(
            icon_button_builder(
                SharedString::from(format!("git-history-unpushed-{index}")),
                c,
                IconName::ArrowUp,
            )
            .variant(action_variant(&c))
            .size(ButtonSize::IconXs)
            .tooltip(format!("Not pushed yet \u{2014} {}", cm.short_hash))
            .render()
            .flex_none()
            .on_click(move |_: &ClickEvent, _w, cx| {
                cx.stop_propagation();
                open_view.update(cx, |this, cx| this.open_history_commit(index, cx));
            }),
        );
    }

    let mut meta = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .overflow_hidden()
        .text_size(c.text(10.5))
        .text_color(c.muted)
        .child(avatar)
        .child(
            div()
                .min_w_0()
                .flex_shrink()
                .truncate()
                .child(SharedString::from(cm.author_name.clone())),
        )
        .child(div().flex_none().child("\u{b7}"))
        .child(
            div()
                .flex_none()
                .child(SharedString::from(short_relative(cm.timestamp))),
        );
    if parts.hash {
        meta = meta.child(div().flex_none().child("\u{b7}")).child(
            div()
                .flex_none()
                .text_color(c.muted.opacity(0.7))
                .child(SharedString::from(cm.short_hash.clone())),
        );
    }
    meta = meta.child(div().flex_1());
    if parts.refs {
        if let Some(label) = cm.refs.first() {
            meta = meta.child(
                div()
                    .flex_shrink()
                    .min_w_0()
                    .max_w(px(120.0))
                    .truncate()
                    .px(px(5.0))
                    .rounded_sm()
                    .bg(c.accent.opacity(0.14))
                    .text_color(c.accent)
                    .child(SharedString::from(label.clone())),
            );
        }
    }
    if parts.stat {
        if cm.insertions > 0 {
            meta = meta.child(
                div()
                    .flex_none()
                    .text_color(c.success)
                    .child(SharedString::from(format!("+{}", cm.insertions))),
            );
        }
        if cm.deletions > 0 {
            meta = meta.child(
                div()
                    .flex_none()
                    .text_color(c.error)
                    .child(SharedString::from(format!("\u{2212}{}", cm.deletions))),
            );
        }
    }

    let tip = SharedString::from(format!(
        "{}\n{} \u{b7} {}",
        cm.subject, cm.author_name, cm.short_hash
    ));
    row_shape(div(), &c)
        .id(("git-history-row", index))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(3.0))
        .h(c.space(46.0))
        .px(px(10.0))
        .overflow_hidden()
        .cursor_pointer()
        .when(state.selected, |d| d.bg(c.selected_fill))
        .when(!state.selected, |d| {
            d.hover(|s| s.bg(c.accent.opacity(0.5)))
        })
        .child(subject_line)
        .child(meta)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_: &ClickEvent, _w, cx| {
            click_view.update(cx, |this, cx| this.open_history_commit(index, cx));
        })
        .on_mouse_down(
            gpui::MouseButton::Right,
            move |ev: &MouseDownEvent, _w, cx| {
                menu_view.update(cx, |this, cx| {
                    this.history_selected = Some(index);
                    this.history_menu = Some((index, ev.position));
                    cx.notify();
                });
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_drop_in_priority_order() {
        assert_eq!(
            row_parts(WidthClass::Narrow),
            RowParts {
                hash: false,
                stat: false,
                refs: false
            }
        );
        assert_eq!(
            row_parts(WidthClass::Regular),
            RowParts {
                hash: true,
                stat: false,
                refs: false
            }
        );
        assert_eq!(
            row_parts(WidthClass::Wide),
            RowParts {
                hash: true,
                stat: true,
                refs: true
            }
        );
    }

    #[test]
    fn only_the_newest_ahead_commits_are_unpushed() {
        assert!(is_unpushed(0, 2));
        assert!(is_unpushed(1, 2));
        assert!(!is_unpushed(2, 2));
        assert!(!is_unpushed(0, 0));
    }

    #[test]
    fn avatar_initial_skips_symbols() {
        assert_eq!(initial("Snenjih"), "S");
        assert_eq!(initial("  ~anna"), "A");
        assert_eq!(initial(""), "?");
    }
}
