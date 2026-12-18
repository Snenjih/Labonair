// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

/// Resolved location of the tab list and global-menu chrome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabsChromeLayout {
    /// The tab list lives in the Tabs dock.
    Sidebar,
    /// The tab strip and global menu occupy the top titlebar.
    Top,
    /// The tab strip and global menu sit above the statusbar.
    Bottom,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, SettingsContent, ThemeSettings};
    use labonair_settings_content::appearance::TabBarPosition;

    #[test]
    fn layout_resolves_sidebar_top_and_bottom() {
        let mut content = SettingsContent::default();
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.tabs_chrome_layout(), TabsChromeLayout::Top);

        content.appearance.tab_bar_position = Some(TabBarPosition::Bottom);
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.tabs_chrome_layout(), TabsChromeLayout::Bottom);

        content.appearance.tabs_location = Some("sidebar".to_string());
        assert_eq!(
            ThemeSettings::from_settings(&content).tabs_chrome_layout(),
            TabsChromeLayout::Sidebar
        );
    }
}
