# Open tasks

Open work only. Finished tasks (R00–R08 done, R07-004/005/006, R09-001/002/004/005, R11-001) live in [`../archive/rework-done/`](../archive/rework-done/); everything older is in git history (tag `pre-cleanup-2026-11-21`).
This is a backlog, not a gate: a direct user request always takes precedence. Status below comes from a code/commit audit on 2026-11-21 — "code exists" is not the same as natively verified.

| Task | State | What is left |
|---|---|---|
| R07-001 product-surface acceptance | Partial | Native visual-state matrix (one open box); also covers the visual checks of closed R07-004/005 and R09-001..005 |
| R07-007 transitional-edge review | Open | Review remaining transitional edges in `scripts/crate-graph.toml` |
| R07-008 multi-instance / detached sessions | Partial | Code landed (4cc0d575); acceptance boxes unchecked, needs two-process tests |
| R12-001 jump routes and hop prompts | Code complete | Gate-tested; native visual check pending; no real multi-hop network check (only the in-process e2e) |
| R12-002 forward engine and daemon | Code complete | Gate-tested incl. in-process russh e2e `forwards_e2e`; real-network and detached-daemon runtime check pending |
| R12-003 forwards UI and integration | Code complete | Gate-tested; native visual check of popover, editor, route display and prompts pending |
| R13-001 smart command-palette search | Code complete | Smart search implemented and gate-tested; native review covered all six specified states |
| R08-010 actionable notifications | In progress | Focused action/toast lifecycle tests and native visual review of the dropdown and PR toast |
| R09-003 editor E2 editing | Partial | Splits dropped (view groups, ADR 0005); verify command registration/keymap overrides, multi-select on folded views |
| R09-006 editor E5 git gutter/review | Partial | Core + bridge done; verify alignment after reload, notification routing, settings records |
| R09-007 editor E6 persistence/polish | Partial | Persistence, save policies, autosave exist; need failure/conflict tests, P2 deferral list |
| R10-001 Ciel design system | Partial | Light theme + Gallery visual check, view sweep, gates |
| R10-002 UI overhaul | Partial | workspace tests, `check-crate-deps.sh`, `git diff --check` boxes |
| R14-001 power-user platform WP0 baseline and decisions | Done | Nothing; baseline and decisions are in `SPEC-power-user-platform-2026-12-02-progress.md` |
| R14-002 power-user platform WP1 settings priority 1 | Done | WP1.1–1.9 (ADR 0030–0032); visual and macOS checks open (headless Linux) |
| R14-003 power-user platform WP2 agent resume quick fixes | Done | Gate-tested; native check of the held-back banner note open (headless Linux) |
| R14-004 power-user platform WP3 key modes and sequence hints | Done | Gate-tested (ADR 0033); visual check open (headless Linux) |
| R14-005 power-user platform WP4 typed commands | Done | Visual verification open (headless); targets for further pane commands not migrated |

New work: copy [`TASK-TEMPLATE.md`](TASK-TEMPLATE.md).
