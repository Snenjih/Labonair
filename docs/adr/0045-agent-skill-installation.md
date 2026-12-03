# 0045 — User agent-skill installation

## Status

Accepted

## Context

WP9 adds a reusable `labonair` Agent Skill and commands to install, inspect,
show, and remove it for Claude Code and Codex. Installation writes files under
agent-specific user or project skill directories. Existing files may belong to
the user or another tool and must remain untouched unless the user supplies
`--force`. The palette action must show exact paths and wait for an explicit
Notifications action before writing.

## Decision

- `labonair-cli` owns the skill text, destination resolution, status detection,
  install plan, and filesystem mutations. This capability remains in the
  existing CLI crate; no new crate boundary is introduced.
- User-scope Claude Code paths follow `CLAUDE_CONFIG_DIR` (default
  `~/.claude`) and append `skills/labonair`. User-scope Codex paths use
  `CODEX_HOME/skills/labonair` when set and otherwise `~/.agents/skills/labonair`.
  Project scope uses `.claude/skills/labonair` and `.agents/skills/labonair`
  under the current project directory.
- Setup is idempotent and only writes the generated `SKILL.md`. A foreign or
  modified file is preserved unless `--force` is explicit. Removal deletes
  only an exact generated `SKILL.md`; it leaves modified content and all other
  files in place, and removes parent directories only when empty.
- `--dry-run` is read-only. JSON output uses stable agent, path, status, and
  action fields. Status values are `current`, `outdated`, `missing`, `foreign`,
  `unreadable`, and `unsupported`.
- The palette contribution uses the CLI owner plan and a retained notification
  that lists every target path. Its Install action revalidates the plan before
  writing. Dismissing the notification makes no change.
- The skill instructs agents to query the installed CLI's own `help`, command
  catalog, and method descriptions at use time so the guide stays current when
  the binary changes.
- This phase installs no lifecycle hooks. Direct skill directories have no
  common hook format, and WP8 agent-report hooks need a separate token-safe
  owner-to-pane reporting contract. `terminal.agentSessionNaming` is deferred
  until an agent can name its owning pane through such a contract.

## Consequences

- Installing the skill is an explicit user or project filesystem write.
- This phase enumerates only Claude Code and Codex targets; unknown `--agent`
  values are usage errors. `unsupported` remains reserved until a known agent
  target lacks an installation contract.
- Setup never follows symlinks in a target directory and uses atomic file
  replacement for Labonair-owned content.
- Claude `CLAUDE_CONFIG_DIR`, Codex `CODEX_HOME`, and temporary HOME roots can
  be tested without touching a real agent installation.
- Agent hooks and session naming remain separate work; skill presence alone
  does not alter terminal behavior.
