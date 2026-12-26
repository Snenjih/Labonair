// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Overlay listing the continuations of a pending key chord
//! (`workspace.showKeySequenceHints`).

use gpui::{
    div, px, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Window,
};
use labonair_settings::{Settings, SettingsStore, WorkspaceSettings};
use labonair_theme::ThemeStore;
use labonair_ui_kit::{dialog_surface, kbd_row, Palette};

/// Most rows shown; the rest is summarised.
const MAX_ROWS: usize = 16;

pub struct KeySequenceHints {
    theme: Entity<ThemeStore>,
}

impl KeySequenceHints {
    pub fn new(theme: Entity<ThemeStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.observe_pending_input(window, |_, _, cx| cx.notify())
            .detach();
        if cx.has_global::<SettingsStore>() {
            cx.observe_global::<SettingsStore>(|_, cx| cx.notify())
                .detach();
        }
        Self { theme }
    }
}

impl Render for KeySequenceHints {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let probe = labonair_ui_kit::render_probe::enter("key_hints", cx);
        let enabled = WorkspaceSettings::try_get(cx)
            .is_none_or(|settings| settings.show_key_sequence_hints());
        let Some((typed, continuations)) = enabled
            .then(|| crate::modes::pending_continuations(window, cx))
            .flatten()
        else {
            return div();
        };
        let palette = Palette::from_theme(self.theme.read(cx));
        let typed = typed
            .iter()
            .map(|key| key.unparse())
            .collect::<Vec<_>>()
            .join(" ");
        let hidden = continuations.len().saturating_sub(MAX_ROWS);
        let rows = continuations.into_iter().take(MAX_ROWS).map(|next| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(kbd_row(
                    labonair_keymap::keystroke_tokens(&next.key),
                    palette,
                ))
                .child(SharedString::from(next.label))
        });
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_size(labonair_ui_kit::ui_text(cx, 11.0))
            .child(
                div()
                    .text_color(palette.muted)
                    .child(SharedString::from(format!("{typed} \u{2026}"))),
            )
            .children(rows);
        if hidden > 0 {
            card = card.child(
                div()
                    .text_color(palette.muted)
                    .child(SharedString::from(format!("+{hidden} more"))),
            );
        }
        div()
            .absolute()
            .right(px(12.0))
            .bottom(px(36.0))
            .child(
                dialog_surface("key-sequence-hints", palette)
                    .p(px(12.0))
                    .child(card),
            )
            .children(probe)
    }
}
