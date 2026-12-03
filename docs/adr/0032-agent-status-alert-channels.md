# 0032: Agent status alert channels and macOS attention adapters

## Status

Accepted

## Context

Agent integration had a fixed tab badge and one `terminal.agentIntegrationNotify` switch for finished agents. Users need channels per status, including a sound and a Dock badge.

## Decision

- `terminal.agentStatusAlerts` holds `needsInput` and `done`, each with `tabBadge`, `notification`, `dockBadge` and `sound`; `terminal.agentAlertVolume` (0.0 to 1.0, default 0.5) sets the sound level. Both are user scope. No other status is offered because none other can be detected.
- Defaults reproduce the previous behaviour. `done.notification` is unset by default and then takes `agentIntegrationNotify`. Removal condition: delete that key and the fallback in the first minor release after the first public release that ships `agentStatusAlerts`.
- The Workspace decides when to alert. Sound (`NSSound`) and Dock badge (`NSDockTile`) are GPUI-free adapters in `labonair-notifications`, the owner of native attention delivery (ADR 0014). No new crate or dependency edge; only two `objc2-app-kit` features.
- Other platforms log once and ignore both channels; their Settings rows are disabled.

## Consequences

- The Dock badge counts agent panes currently in a status with `dockBadge` on; a finished agent counts until it works again or exits.
- The macOS adapters are not built or verified on the Linux development machine.
- `agentIntegrationNotify` no longer has its own Settings row.
