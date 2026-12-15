// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Shared setup of the editor tests.

use super::*;
use gpui::{AppContext, KeyBindingContextPredicate, TestAppContext};
use labonair_settings::content::editor::EditorContent;
use labonair_settings::{SettingsContent, SettingsLayer, SettingsStore};

/// Build an [`EditorSettings`] with `f` applied to a default `editor` area.
pub(super) fn editor_prefs(f: impl FnOnce(&mut EditorContent)) -> EditorSettings {
    let mut c = SettingsContent::default();
    f(&mut c.editor);
    EditorSettings::from_settings(&c)
}

/// Install a `SettingsStore` global whose `User` layer carries `f`'s edits,
/// so `EditorView::apply_prefs` (which reads the global) sees them.
pub(super) fn install_editor_prefs(cx: &mut App, f: impl FnOnce(&mut EditorContent)) {
    let mut c = SettingsContent::default();
    f(&mut c.editor);
    let mut store = SettingsStore::new(std::path::PathBuf::from(
        "/tmp/labonair-editor-tests-unused/config.json",
    ));
    store.register_setting::<EditorSettings>();
    store.set_layer(SettingsLayer::User, c);
    cx.set_global(store);
}

pub(super) fn setup(cx: &mut TestAppContext) -> Entity<EditorView> {
    cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| EditorView::new(theme, cx))
    })
}

pub(super) fn key_context_matches(context: &KeyContext, expression: &str) -> bool {
    let Ok(predicate) = KeyBindingContextPredicate::parse(expression) else {
        return false;
    };
    let contexts = std::slice::from_ref(context);
    predicate.eval_inner(contexts, contexts)
}
