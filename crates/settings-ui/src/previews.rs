// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The live sample rows (editor, terminal, tabs) of the generated Settings pages.

use gpui::{div, AppContext as _, Context, IntoElement, ParentElement, Styled};
use labonair_ui_kit::Palette;

use crate::panes::generic::SectionItem;
use crate::view::SettingsView;

/// A preview row: the sample inset in the settings card.
fn preview_card(c: &Palette, preview: impl IntoElement) -> gpui::AnyElement {
    div()
        .w_full()
        .p(c.space(12.0))
        .child(preview)
        .into_any_element()
}

impl SettingsView {
    pub(crate) fn render_preview_item(
        &mut self,
        item: &SectionItem,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme.clone();
        match item {
            SectionItem::EditorPreview => {
                let preview = self
                    .editor_preview
                    .get_or_insert_with(|| {
                        cx.new(|_| crate::editor_preview::EditorPreview::new(theme))
                    })
                    .clone();
                preview_card(c, preview)
            }
            SectionItem::TerminalPreview => {
                let preview = self
                    .terminal_preview
                    .get_or_insert_with(|| {
                        cx.new(|cx| crate::terminal_preview::TerminalPreview::new(theme, cx))
                    })
                    .clone();
                preview_card(c, preview)
            }
            _ => match self.services.tab_preview {
                Some(preview) => preview_card(c, preview(*c, cx)),
                None => gpui::Empty.into_any_element(),
            },
        }
    }
}
