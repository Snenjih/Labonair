// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The one confirmation dialog for destructive or otherwise consequential
//! actions: a compact card with a title, an explanation and two equal pill
//! buttons. Owners keep the pending state and decide where the overlay is
//! mounted (app workspace or Settings window); this module only draws it.

use gpui::{
    anchored, deferred, div, point, px, AnimationElement, AnyElement, App, ClickEvent, Corner, Div,
    ElementId, IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window,
};

use crate::button::{button, ButtonSize, ButtonVariant};
use crate::dialog::{dialog_surface, modal_overlay_with_exit};
use crate::{ui_text, Palette};

/// How the confirm button is emphasised.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ConfirmTone {
    /// The action loses or ends something; the confirm button is error-tinted.
    #[default]
    Destructive,
    /// The action needs a decision but destroys nothing.
    Neutral,
}

/// Text of a confirmation: what is asked and how the buttons read.
#[derive(Clone, Debug)]
pub struct ConfirmPrompt {
    pub title: SharedString,
    pub message: SharedString,
    pub confirm_label: SharedString,
    pub cancel_label: SharedString,
    pub tone: ConfirmTone,
}

impl ConfirmPrompt {
    /// A destructive prompt with a "Cancel" button.
    pub fn destructive(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            cancel_label: "Cancel".into(),
            tone: ConfirmTone::Destructive,
        }
    }

    /// A non-destructive prompt with a "Cancel" button.
    pub fn neutral(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            tone: ConfirmTone::Neutral,
            ..Self::destructive(title, message, confirm_label)
        }
    }
}

type ClickHandler = dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static;

/// The confirmation overlay: scrim, card and buttons. Drive `closing` from a
/// [`crate::Presence`] like every other dialog.
pub fn confirm_dialog(
    id: impl Into<ElementId>,
    c: Palette,
    closing: bool,
    prompt: &ConfirmPrompt,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnimationElement<Stateful<Div>> {
    let id: ElementId = id.into();
    let on_cancel: Box<ClickHandler> = Box::new(on_cancel);
    let on_confirm: Box<ClickHandler> = Box::new(on_confirm);
    let confirm_variant = match prompt.tone {
        ConfirmTone::Destructive => ButtonVariant::TintedError,
        ConfirmTone::Neutral => ButtonVariant::Action,
    };
    let buttons = div()
        .flex()
        .flex_row()
        .gap(c.space(8.0))
        .child(
            button(
                (id.clone(), "cancel"),
                c,
                ButtonVariant::Filled,
                ButtonSize::Lg,
            )
            .flex_1()
            .justify_center()
            .child(prompt.cancel_label.clone())
            .on_click(move |e, w, cx| on_cancel(e, w, cx)),
        )
        .child(
            button((id.clone(), "confirm"), c, confirm_variant, ButtonSize::Lg)
                .flex_1()
                .justify_center()
                .child(prompt.confirm_label.clone())
                .on_click(move |e, w, cx| on_confirm(e, w, cx)),
        );
    modal_overlay_with_exit(
        (id.clone(), "overlay"),
        c,
        closing,
        dialog_surface((id, "card"), c)
            .w(px(320.0))
            .max_w_full()
            .gap(c.space(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(c.space(6.0))
                    .child(
                        div()
                            .text_size(ui_text(cx, 15.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.fg)
                            .child(prompt.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(ui_text(cx, 13.0))
                            .text_color(c.muted)
                            .child(prompt.message.clone()),
                    ),
            )
            .child(buttons),
    )
}

/// Lift `overlay` (an absolutely filling element such as [`confirm_dialog`])
/// to the window layer, sized to the whole window, for a view that is embedded
/// in a larger surface such as an inline Settings section.
pub fn window_overlay(window: &Window, overlay: impl IntoElement) -> AnyElement {
    let viewport = window.viewport_size();
    deferred(
        anchored()
            .position(point(px(0.0), px(0.0)))
            .anchor(Corner::TopLeft)
            .child(div().w(viewport.width).h(viewport.height).child(overlay)),
    )
    .into_any_element()
}

/// [`confirm_dialog`] on the window layer; see [`window_overlay`].
pub fn confirm_dialog_floating(
    id: impl Into<ElementId>,
    c: Palette,
    prompt: &ConfirmPrompt,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    window_overlay(
        window,
        confirm_dialog(id, c, false, prompt, on_cancel, on_confirm, cx),
    )
}
