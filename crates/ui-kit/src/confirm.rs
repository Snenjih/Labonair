// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The one confirmation dialog for destructive or otherwise consequential
//! actions: a compact card with a title, an explanation and two equal pill
//! buttons. Owners keep the pending state and decide where the overlay is
//! mounted (app workspace or Settings window); this module only draws it.

use std::rc::Rc;

use gpui::{
    anchored, deferred, div, point, px, AnimationElement, AnyElement, App, ClickEvent, Corner, Div,
    ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window,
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
type ChooseHandler = dyn Fn(usize, &ClickEvent, &mut Window, &mut App) + 'static;
type DismissHandler = dyn Fn(&mut Window, &mut App) + 'static;

/// One button of a [`ChoicePrompt`].
#[derive(Clone, Debug)]
pub struct Choice {
    pub label: SharedString,
    pub variant: ButtonVariant,
}

impl Choice {
    pub fn new(label: impl Into<SharedString>, variant: ButtonVariant) -> Self {
        Self {
            label: label.into(),
            variant,
        }
    }
}

/// Text and buttons of a decision with any number of answers. `detail` is an
/// optional line between title and message (a path, a host name).
#[derive(Clone, Debug)]
pub struct ChoicePrompt {
    pub title: SharedString,
    pub detail: Option<SharedString>,
    pub message: SharedString,
    pub choices: Vec<Choice>,
    pub width: f32,
}

impl ChoicePrompt {
    pub fn new(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        choices: Vec<Choice>,
    ) -> Self {
        Self {
            title: title.into(),
            detail: None,
            message: message.into(),
            choices,
            width: 320.0,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

/// Escape handling for a choice dialog: the card takes `focus` and calls
/// `on_dismiss` on Escape.
pub struct ChoiceDismiss {
    focus: FocusHandle,
    on_dismiss: Box<DismissHandler>,
}

impl ChoiceDismiss {
    pub fn new(focus: &FocusHandle, on_dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            focus: focus.clone(),
            on_dismiss: Box::new(on_dismiss),
        }
    }
}

/// The decision overlay behind every confirmation: scrim, card and one equal
/// pill per choice. `on_choose` receives the index into `prompt.choices`.
/// Drive `closing` from a [`crate::Presence`] like every other dialog.
pub fn choice_dialog(
    id: impl Into<ElementId>,
    c: Palette,
    closing: bool,
    prompt: &ChoicePrompt,
    dismiss: Option<ChoiceDismiss>,
    on_choose: impl Fn(usize, &ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnimationElement<Stateful<Div>> {
    let id: ElementId = id.into();
    let on_choose: Rc<ChooseHandler> = Rc::new(on_choose);
    let buttons = prompt.choices.iter().enumerate().fold(
        div().flex().flex_row().gap(c.space(8.0)),
        |row, (index, choice)| {
            let on_choose = on_choose.clone();
            row.child(
                button(
                    (id.clone(), SharedString::from(index.to_string())),
                    c,
                    choice.variant,
                    ButtonSize::Lg,
                )
                .flex_1()
                .justify_center()
                .child(choice.label.clone())
                .on_click(move |e, w, cx| on_choose(index, e, w, cx)),
            )
        },
    );
    let mut text = div().flex().flex_col().gap(c.space(6.0)).child(
        div()
            .text_size(ui_text(cx, 15.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c.fg)
            .child(prompt.title.clone()),
    );
    if let Some(detail) = &prompt.detail {
        text = text.child(
            div()
                .text_size(ui_text(cx, 13.0))
                .text_color(c.fg)
                .child(detail.clone()),
        );
    }
    text = text.child(
        div()
            .text_size(ui_text(cx, 13.0))
            .text_color(c.muted)
            .child(prompt.message.clone()),
    );
    let mut card = dialog_surface((id.clone(), "card"), c)
        .w(px(prompt.width))
        .max_w_full()
        .gap(c.space(16.0))
        .child(text)
        .child(buttons);
    if let Some(ChoiceDismiss { focus, on_dismiss }) = dismiss {
        card = card
            .track_focus(&focus)
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    on_dismiss(window, cx);
                    cx.stop_propagation();
                }
            });
    }
    modal_overlay_with_exit((id, "overlay"), c, closing, card)
}

/// The two-answer confirmation: [`choice_dialog`] with a cancel and a
/// confirm pill.
pub fn confirm_dialog(
    id: impl Into<ElementId>,
    c: Palette,
    closing: bool,
    prompt: &ConfirmPrompt,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnimationElement<Stateful<Div>> {
    let on_cancel: Box<ClickHandler> = Box::new(on_cancel);
    let on_confirm: Box<ClickHandler> = Box::new(on_confirm);
    let confirm_variant = match prompt.tone {
        ConfirmTone::Destructive => ButtonVariant::TintedError,
        ConfirmTone::Neutral => ButtonVariant::Action,
    };
    let choices = ChoicePrompt::new(
        prompt.title.clone(),
        prompt.message.clone(),
        vec![
            Choice::new(prompt.cancel_label.clone(), ButtonVariant::Filled),
            Choice::new(prompt.confirm_label.clone(), confirm_variant),
        ],
    );
    choice_dialog(
        id,
        c,
        closing,
        &choices,
        None,
        move |index, e, w, cx| match index {
            0 => on_cancel(e, w, cx),
            _ => on_confirm(e, w, cx),
        },
        cx,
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
