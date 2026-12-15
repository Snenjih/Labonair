// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    OPERATION_FAILED,
    "hosts_ui.operation_failed",
    Error,
    "Operation failed",
    ""
);
