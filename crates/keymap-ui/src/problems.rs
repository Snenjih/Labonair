// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    KEYMAP_DIAGNOSTICS,
    "keymap_ui.keymap_diagnostics",
    Error,
    "Keymap diagnostics",
    ""
);
transient!(
    KEYMAP_DIAGNOSTICS_WARNING,
    "keymap_ui.keymap_diagnostics_warning",
    Warning,
    "Keymap diagnostics",
    ""
);
transient!(
    OPERATION_FAILED,
    "keymap_ui.operation_failed",
    Error,
    "Operation failed",
    ""
);
