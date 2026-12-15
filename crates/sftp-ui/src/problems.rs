// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Problem specs of the SFTP browser (ADR 0004).

use labonair_problems::{transient, Disposition, ProblemSpec, Severity};

transient!(
    OPERATION_FAILED,
    "sftp.operation_failed",
    Error,
    "Operation failed",
    ""
);
pub static SFTP_UNAVAILABLE: ProblemSpec = ProblemSpec {
    id: "sftp.unavailable",
    severity: Severity::Error,
    disposition: Disposition::Blocking,
    title: "SFTP connection unavailable",
    detail: "Press Enter to reconnect.",
    actions: &[],
    has_log: true,
};
