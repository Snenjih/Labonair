# Labonair documentation

Authority order when sources disagree: the user's current decision → these documents → accepted ADRs → open tasks ([tasks/](tasks/)).

| Document | Content |
|---|---|
| [product.md](product.md) | Product identity, non-goals |
| [architecture.md](architecture.md) | Layers, dependency rules, composition root, runtime, repository layout |
| [modules.md](modules.md) | Module/crate rules and the capability ownership matrix |
| [registries.md](registries.md) | Registry contracts (commands, panels, themes, …) |
| [workspace-model.md](workspace-model.md) | Workspaces, shared Spaces, pane model, session restore |
| [settings.md](settings.md) | Settings ownership, value model, scope, persistence and UI contract |
| [design-system.md](design-system.md) | UI-kit and visual consistency rules |
| [host-protocol.md](host-protocol.md) | Session host wire protocol: framing, versions, messages, compatibility |
| [security.md](security.md) | Threat model, trust boundaries, secrets, AI guards, remote access, session host |
| [scripting.md](scripting.md) | User `init.lua` scripting contract and current runtime status |
| [automation.md](automation.md) | CLI, control socket, event catalog, MCP bridge |
| [performance.md](performance.md) | Budgets and baselines |
| [testing.md](testing.md) | Visual verification and native capture runbook |
| [release.md](release.md) | Versioning, packaging, signing (conditional), updater, CI/release workflows, rollback, platforms |
| [gotchas.md](gotchas.md) | Non-obvious GPUI / terminal / settings / build API discoveries, grouped by topic |
| [lint-rules.md](lint-rules.md) | Clippy and repo guards, and the problem each one prevents |
| [LICENSES.md](LICENSES.md) | Third-party license notes |
| [ideas/](ideas/) | Non-normative exploratory ideas |
| [tasks/](tasks/) | Open task backlog and native verification checklist |
| [adr/](adr/README.md) | Architecture decision records: only decisions that hold today; rules in the README |
