// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transient problem specs of this crate (ADR 0004).

use labonair_problems::transient;

transient!(
    CREATE_BRANCH_FAILED,
    "panel_scm.create_branch_failed",
    Error,
    "Create branch failed",
    ""
);
transient!(
    CREATE_TAG_FAILED,
    "panel_scm.create_tag_failed",
    Error,
    "Create tag failed",
    ""
);
transient!(
    GIT_STATUS_REFRESH_FAILED,
    "panel_scm.git_status_refresh_failed",
    Error,
    "Git status refresh failed",
    ""
);
transient!(
    OPERATION_FAILED,
    "panel_scm.operation_failed",
    Error,
    "Operation failed",
    ""
);
transient!(
    DIFF_LOAD_FAILED,
    "scm.diff_load_failed",
    Error,
    "Diff load failed",
    ""
);
