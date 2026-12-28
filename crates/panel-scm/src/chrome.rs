// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Width classes and layout-dependent surface helpers shared by the panel's
//! header, rows, footer and composer.

use gpui::{px, Styled};
use labonair_ui_kit::{ButtonVariant, Palette};

/// How much horizontal room the panel has. The dock can be dragged between its
/// minimum and a wide column; each class decides what a control may show.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(crate) enum WidthClass {
    /// Icons only; paths, hashes and secondary text are dropped.
    Narrow,
    #[default]
    Regular,
    Wide,
}

const NARROW_BELOW: f32 = 260.0;
const WIDE_FROM: f32 = 360.0;

impl WidthClass {
    pub(crate) fn from_width(width: f32) -> Self {
        if width < NARROW_BELOW {
            Self::Narrow
        } else if width < WIDE_FROM {
            Self::Regular
        } else {
            Self::Wide
        }
    }

    pub(crate) fn is_narrow(self) -> bool {
        self == Self::Narrow
    }
}

/// Selection / hover shape of a list row: a rounded, inset card row when the
/// dock is a card, an edge-to-edge square row when flush.
pub(crate) fn row_shape<E: Styled>(el: E, c: &Palette) -> E {
    if c.is_framed() {
        el.rounded(px(c.radius.md)).mx(px(4.0))
    } else {
        el
    }
}

/// Inline form block (new branch, new tag): an inset bordered card in the
/// comfortable layout, a full-width section with a hairline when flush.
pub(crate) fn form_block<E: Styled>(el: E, c: &Palette) -> E {
    if c.is_framed() {
        el.m(px(6.0))
            .p(px(6.0))
            .rounded(px(c.radius.md))
            .border_1()
            .border_color(c.sidebar_border)
    } else {
        el.p(px(8.0)).border_b_1().border_color(c.sidebar_border)
    }
}

/// Secondary action buttons: outlined cards in the comfortable layout, plain
/// text buttons when flush (an outline reads as a floating card there).
pub(crate) fn action_variant(c: &Palette) -> ButtonVariant {
    if c.is_framed() {
        ButtonVariant::Outlined
    } else {
        ButtonVariant::Subtle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_theme::Theme;
    use labonair_ui_kit::UiTheme;

    struct TestTheme(Theme);

    impl UiTheme for TestTheme {
        fn theme(&self) -> &Theme {
            &self.0
        }
    }

    fn test_palette() -> Palette {
        Palette::from_theme(&TestTheme(Theme::dark()))
    }

    #[test]
    fn action_buttons_follow_the_layout() {
        let mut c = test_palette();
        c.pane_layout = labonair_ui_kit::PaneLayoutStyle::Comfortable;
        assert_eq!(action_variant(&c), ButtonVariant::Outlined);
        c.pane_layout = labonair_ui_kit::PaneLayoutStyle::Compact;
        assert_eq!(action_variant(&c), ButtonVariant::Subtle);
    }

    #[test]
    fn width_classes_split_at_the_documented_thresholds() {
        assert_eq!(WidthClass::from_width(200.0), WidthClass::Narrow);
        assert_eq!(WidthClass::from_width(259.9), WidthClass::Narrow);
        assert_eq!(WidthClass::from_width(260.0), WidthClass::Regular);
        assert_eq!(WidthClass::from_width(359.9), WidthClass::Regular);
        assert_eq!(WidthClass::from_width(360.0), WidthClass::Wide);
    }
}
