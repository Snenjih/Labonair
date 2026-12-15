// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    COPY_FAILED,
    "panel_explorer.copy_failed",
    Error,
    "Copy failed",
    ""
);
transient!(
    FILE_OPERATION_FAILED,
    "panel_explorer.file_operation_failed",
    Error,
    "File operation failed",
    ""
);
transient!(
    FOLDER_LOAD_FAILED,
    "panel_explorer.folder_load_failed",
    Error,
    "Folder load failed",
    ""
);
transient!(
    MOVE_FAILED,
    "panel_explorer.move_failed",
    Error,
    "Move failed",
    ""
);
transient!(
    NOT_SUPPORTED_OVER_SSH_YET,
    "panel_explorer.not_supported_over_ssh_yet",
    Error,
    "Not supported over SSH yet",
    ""
);
transient!(
    PASTE_FAILED,
    "panel_explorer.paste_failed",
    Error,
    "Paste failed",
    ""
);
transient!(
    OPERATION_FAILED,
    "panel_explorer.operation_failed",
    Error,
    "Operation failed",
    ""
);
