// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    INVALID_SETTING,
    "settings_ui.invalid_setting",
    Error,
    "Invalid setting",
    ""
);
transient!(
    INVALID_SETTINGS_SECTION,
    "settings_ui.invalid_settings_section",
    Error,
    "Invalid settings section",
    ""
);
transient!(
    PROJECT_SETTINGS_SYNTAX_ERROR,
    "settings_ui.project_settings_syntax_error",
    Error,
    "Project settings syntax error",
    ""
);
transient!(
    PROJECT_SETTING_IGNORED,
    "settings_ui.project_setting_ignored",
    Warning,
    "Project setting ignored",
    ""
);
transient!(
    SETTINGS_FILE_SYNTAX_ERROR,
    "settings_ui.settings_file_syntax_error",
    Error,
    "Settings file syntax error",
    ""
);
transient!(
    UNKNOWN_SETTINGS_KEY,
    "settings_ui.unknown_settings_key",
    Warning,
    "Unknown settings key",
    ""
);
transient!(
    OPERATION_FAILED,
    "settings_ui.operation_failed",
    Error,
    "Operation failed",
    ""
);
