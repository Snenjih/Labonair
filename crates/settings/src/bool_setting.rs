// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! One boolean leaf of the settings tree that a feature owner can flip.

use gpui::App;
use labonair_settings_content::SettingsContent;

use crate::SettingsStore;

/// Accessors for one boolean setting. `get` reads the merged value (defaults are
/// always populated); `set` writes the user layer.
pub struct BoolSetting {
    pub get: fn(&SettingsContent) -> bool,
    pub set: fn(&mut SettingsContent, bool),
}

impl BoolSetting {
    /// Merged value, or `None` while no store is installed.
    pub fn value(&self, cx: &App) -> Option<bool> {
        let store = cx.try_global::<SettingsStore>()?;
        Some((self.get)(store.merged()))
    }

    /// Writes the negated merged value to the user layer.
    pub fn flip(&self, cx: &mut App) -> Result<(), String> {
        let Some(store) = cx.try_global::<SettingsStore>() else {
            return Err("settings are not loaded".to_owned());
        };
        let next = !(self.get)(store.merged());
        cx.global_mut::<SettingsStore>()
            .update_user_settings(|content| (self.set)(content, next))
    }
}

/// `BoolSetting` for `content.<area>.<field>: Option<bool>` with the given
/// default when unset.
#[macro_export]
macro_rules! bool_setting {
    ($area:ident . $field:ident, $default:literal) => {
        $crate::BoolSetting {
            get: |c| c.$area.$field.unwrap_or($default),
            set: |c, value| c.$area.$field = Some(value),
        }
    };
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_settings_content::SettingsContent;

    use super::*;

    const WORD_WRAP: BoolSetting = crate::bool_setting!(editor.editor_word_wrap, false);

    #[test]
    fn set_and_get_round_trip_through_the_content_tree() {
        let mut content = SettingsContent::defaults();
        let before = (WORD_WRAP.get)(&content);
        (WORD_WRAP.set)(&mut content, !before);
        assert_eq!((WORD_WRAP.get)(&content), !before);
    }

    #[gpui::test]
    fn flip_writes_the_negated_value_to_the_user_layer(cx: &mut TestAppContext) {
        let directory =
            std::env::temp_dir().join(format!("labonair-bool-setting-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create settings directory");
        let path = directory.join(labonair_settings_json::config_file::CONFIG_FILE);
        std::fs::write(&path, "{}\n").expect("create settings file");
        cx.update(|cx| {
            assert_eq!(WORD_WRAP.value(cx), None);
            assert!(WORD_WRAP.flip(cx).is_err());
            cx.set_global(SettingsStore::new(path));
            assert_eq!(WORD_WRAP.value(cx), Some(false));
            WORD_WRAP.flip(cx).expect("flip succeeds");
            assert_eq!(WORD_WRAP.value(cx), Some(true));
        });
        std::fs::remove_dir_all(directory).expect("remove settings directory");
    }
}
