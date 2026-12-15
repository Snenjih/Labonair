// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! What a feature contributes to a pane's header. The data is typed so
//! [`crate::pane_bar`] draws every contribution alike; features never style
//! header controls themselves.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement, Pixels, Point, SharedString, Window};

use crate::icon::IconName;

pub(crate) type HeaderPress = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

pub(crate) enum HeaderFace {
    Icon(IconName),
    Label(SharedString),
}

/// One button in a pane header.
pub struct HeaderAction {
    pub(crate) key: &'static str,
    pub(crate) face: HeaderFace,
    pub(crate) tooltip: SharedString,
    pub(crate) selected: bool,
    pub(crate) disabled: bool,
    pub(crate) opens_menu: bool,
    pub(crate) on_press: HeaderPress,
}

impl HeaderAction {
    fn new(
        key: &'static str,
        face: HeaderFace,
        tooltip: impl Into<SharedString>,
        on_press: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            key,
            face,
            tooltip: tooltip.into(),
            selected: false,
            disabled: false,
            opens_menu: false,
            on_press: Rc::new(on_press),
        }
    }

    /// An icon button. `key` is unique within one header.
    pub fn icon(
        key: &'static str,
        icon: IconName,
        tooltip: impl Into<SharedString>,
        on_press: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::new(key, HeaderFace::Icon(icon), tooltip, on_press)
    }

    /// A text button.
    pub fn label(
        key: &'static str,
        label: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
        on_press: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::new(key, HeaderFace::Label(label.into()), tooltip, on_press)
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The action toggles a popup at the pointer, so it fires on press: firing
    /// on release would reopen a popup that the press just dismissed.
    pub fn opens_menu(mut self) -> Self {
        self.opens_menu = true;
        self
    }
}

/// One entry of the contributed part of a header.
pub enum HeaderItem {
    Action(HeaderAction),
    /// Read-only state, e.g. a diff stat or a refresh age.
    Status(AnyElement),
}

/// Everything one contributor adds to a pane header.
#[derive(Default)]
pub struct HeaderContribution {
    /// Context after the title, e.g. a breadcrumb. Replaces the pane's plain
    /// path text.
    pub detail: Option<AnyElement>,
    pub items: Vec<HeaderItem>,
}

impl HeaderContribution {
    pub fn action(&mut self, action: HeaderAction) {
        self.items.push(HeaderItem::Action(action));
    }

    pub fn status(&mut self, status: impl IntoElement) {
        self.items
            .push(HeaderItem::Status(status.into_any_element()));
    }

    /// Append `other`; the first detail wins.
    pub fn extend(&mut self, other: HeaderContribution) {
        self.detail = self.detail.take().or(other.detail);
        self.items.extend(other.items);
    }
}
