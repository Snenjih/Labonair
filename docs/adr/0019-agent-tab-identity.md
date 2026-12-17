# ADR 0019: Agent tab identity and optional status tracking

## Status

Accepted

## Context

The optional agent-status integration also gated the agent identity stored on a pane. Turning status tracking off therefore replaced a recognized agent's tab mark with the generic terminal icon.

## Decision

1. The Workspace records supported-agent identity separately from status tracking and uses the identity for tab icons whenever the foreground process or title identifies an agent.
2. Workspace agent-integration settings and their per-agent switches gate status tracking, activity markers, notifications, and keep-awake behavior. They do not gate agent tab marks. The settings live under General › Workspace; activity and alert preferences live under Notifications & Activity.
3. The four tracked statuses are `Working`, `Blocked`, `Error`, and `Done`. Each has an independent activity-marker switch and alert-channel settings.
4. If no supported agent is recognized, tab icon resolution falls through to the foreground program or pane kind as before.

## Consequences

- Agent tab marks remain available when optional status integration is disabled.
- Status and notification behavior remains controlled by user-only Workspace settings.
