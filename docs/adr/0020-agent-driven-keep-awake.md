# 0020: Agent-driven keep-awake

## Status

Accepted

## Context

Agent integrations already detect terminal agents and debounce their states in Workspace. Users need the machine to stay awake while any detected agent is unfinished, including agents waiting for input, with a configurable grace period after the last agent finishes.

## Decision

- Add opt-in keep-awake and a configurable post-completion delay (default 10 minutes) to terminal agent integration settings.
- Workspace owns the active-agent count and delay lifecycle. `Working` and `NeedsInput` count as active; `Done`, missing, or disabled integrations do not.
- Use a small platform integration crate to hold an OS sleep-prevention request. On macOS it runs the system `caffeinate` utility with an idle-system-sleep assertion. Other platforms report unsupported until they have a native implementation. Dropping the handle releases the request; app exit also releases it.
- The feature only applies while the Labonair app process is running. It does not prevent lid-close or explicit user-requested sleep, and does not transfer responsibility to detached session hosts.

## Consequences

- The Workspace depends on one narrow platform service; platform-specific process handling stays outside the UI and agent-state code.
- Non-macOS platforms cannot provide the feature yet; acquisition failure is logged and retried while enabled.
- Agent status remains best-effort because terminal UI classification is heuristic.
