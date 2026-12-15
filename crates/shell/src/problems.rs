// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(BACKGROUND, "shell.background", Error, "Background", "");
transient!(
    CLEAR_COMMAND_PALETTE_HISTORY,
    "shell.clear_command_palette_history",
    Error,
    "Clear Command Palette History",
    ""
);
transient!(
    COULD_NOT_PREPARE_AGENT_SKILL,
    "shell.could_not_prepare_agent_skill",
    Error,
    "Could not prepare agent skill",
    ""
);
transient!(
    COULD_NOT_PREPARE_PATH_INSTALL,
    "shell.could_not_prepare_path_install",
    Error,
    "Could not prepare PATH install",
    ""
);
transient!(NEW_SPACE, "shell.new_space", Error, "New Space", "");
transient!(
    OPEN_PROJECT,
    "shell.open_project",
    Error,
    "Open Project",
    ""
);
transient!(
    OPERATION_FAILED,
    "shell.operation_failed",
    Error,
    "Operation failed",
    ""
);
transient!(
    OPERATION_WARNING,
    "shell.operation_warning",
    Warning,
    "Warning",
    ""
);
