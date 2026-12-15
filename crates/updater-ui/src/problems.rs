// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    COULD_NOT_RESTART_LABONAIR,
    "updater_ui.could_not_restart_labonair",
    Error,
    "Could not restart Labonair",
    ""
);
transient!(
    UPDATE_CHECK_FAILED,
    "updater_ui.update_check_failed",
    Error,
    "Update check failed",
    ""
);
transient!(
    UPDATE_FAILED,
    "updater_ui.update_failed",
    Error,
    "Update failed",
    ""
);
