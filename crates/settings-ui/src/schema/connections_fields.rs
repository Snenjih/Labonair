// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the connections area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Int, Switch, Text};
    vec![
        field_with_details!(
            connections.ssh_connect_timeout_secs,
            "sshConnectTimeoutSecs",
            Int {
                min: 1,
                max: 300,
                step: 1
            },
            "Connect timeout",
            "Time to wait for the initial TCP+SSH handshake before giving up.",
            "s",
            "Hosts can override this default."
        ),
        field_with_details!(
            connections.ssh_keepalive_interval_secs,
            "sshKeepaliveIntervalSecs",
            Int {
                min: 1,
                max: 600,
                step: 1
            },
            "Keep-alive interval",
            "Fallback keep-alive ping interval for hosts that do not set their own.",
            "s",
            "Affects connections opened without a host-specific override."
        ),
        field!(
            connections.ssh_keepalive_max_failures,
            "sshKeepaliveMaxFailures",
            Int {
                min: 1,
                max: 20,
                step: 1
            },
            "Keep-alive max failures",
            "Fallback missed-ping tolerance for hosts that don't set their own."
        ),
        field!(
            connections.forwards_default_listen_host,
            "forwardsDefaultListenHost",
            Text,
            "Default listen address",
            "Address new port forwards listen on (127.0.0.1 keeps them local)."
        ),
        field!(
            connections.forwards_auto_reconnect,
            "forwardsAutoReconnect",
            Switch,
            "Reconnect automatically",
            "Re-establish port forwards when their SSH connection drops."
        ),
        field!(
            connections.forwards_confirm_public_bind,
            "forwardsConfirmPublicBind",
            Switch,
            "Confirm public bind",
            "Ask for confirmation before a forward listens on a non-loopback address."
        ),
    ]
}
