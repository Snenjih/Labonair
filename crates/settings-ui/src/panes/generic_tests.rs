// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;

#[test]
fn sections_become_cards_and_empty_sections_are_dropped() {
    let fields = crate::schema::all_fields();
    let items = [
        SettingsPageItem::SectionHeader("Empty"),
        SettingsPageItem::SectionHeader("Startup"),
        SettingsPageItem::Item("general.restoreWindowState"),
        SettingsPageItem::OwnerSurface(SettingsSurfaceId::new("surface")),
        SettingsPageItem::Item("general.missing"),
    ];
    let leftover = [fields[0]];
    let blocks = section_blocks(&items, &fields, &leftover, &HashSet::new());
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].title, Some("Startup"));
    assert_eq!(blocks[0].items.len(), 2);
    assert_eq!(blocks[1].title, Some("Other"));
}

#[test]
fn inapplicable_rows_and_emptied_sections_disappear() {
    let fields = crate::schema::all_fields();
    let items = [
        SettingsPageItem::SectionHeader("Vim"),
        SettingsPageItem::Item("editor.vimHlsearch"),
        SettingsPageItem::SectionHeader("Hints"),
        SettingsPageItem::Item("editor.editorInlayHints"),
        SettingsPageItem::SubPageLink("inline-hints"),
    ];
    let hidden = HashSet::from(["editor.vimHlsearch", ">inline-hints"]);
    let blocks = section_blocks(&items, &fields, &[], &hidden);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].title, Some("Hints"));
    assert_eq!(blocks[0].items.len(), 1);
}

#[test]
fn slider_readouts_format_by_kind() {
    assert_eq!(slider_readout(13.0, true, Some("pt")), "13 pt");
    assert_eq!(slider_readout(1.5, false, None), "1.50");
}

#[test]
fn sftp_column_values_are_filtered_and_deduplicated_in_order() {
    let value = Value::Array(
        ["modified", "unknown", "size", "modified", "permissions"]
            .into_iter()
            .map(|token| Value::String(token.to_owned()))
            .collect(),
    );
    assert_eq!(
        sftp_visible_columns(Some(&value)),
        [
            SftpColumn::Modified,
            SftpColumn::Size,
            SftpColumn::Permissions
        ]
    );
}

#[test]
fn invalid_or_missing_sftp_column_values_use_the_default() {
    let expected = default_sftp_columns();
    assert_eq!(sftp_visible_columns(None), expected);
    assert_eq!(
        sftp_visible_columns(Some(&Value::String("invalid".to_owned()))),
        expected
    );
}

#[test]
fn font_fallback_values_keep_only_normalized_family_names() {
    let value = serde_json::json!(["  Menlo ", "", 3, "Menlo", "Symbols Nerd Font"]);
    assert_eq!(
        font_list_values(Some(&value)),
        ["Menlo", "Symbols Nerd Font"]
    );
    assert!(font_list_values(None).is_empty());
    assert!(font_list_values(Some(&Value::String("Menlo".to_owned()))).is_empty());
}

#[test]
fn project_scope_disables_only_fields_outside_the_project_whitelist() {
    assert!(!field_disabled_in_scope(
        SettingsScope::User,
        "appearance.appFontSize"
    ));
    assert!(!field_disabled_in_scope(
        SettingsScope::Project,
        "general.restoreWindowState"
    ));
    assert!(field_disabled_in_scope(
        SettingsScope::Project,
        "appearance.appFontSize"
    ));
}
