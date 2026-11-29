# 0019: Smart, personalized command-palette search

## Status

Accepted

## Context

The palette currently offers substring, prefix, and subsequence matching. Root matching joins titles, sections, and aliases into one string, so a category or alias can score like a command title. The default is substring matching. A short MRU list is shown for an empty query, but usage does not affect a typed query. The UI already caches rows between unchanged inputs and the command catalog is small enough for an in-memory linear scan.

The command registry and submenu contracts are UI-free and owner-contributed ([ADR 0018](0018-open-command-and-submenu-contracts.md)). Search metadata and learning therefore need to follow the same ownership rule. Settings search also uses the public legacy `match_score` helper, so palette-specific changes must not silently alter Settings search.

Personalization needs a durable signal. Persisting query-to-command associations makes user-entered text local data and requires a bounded format, a clear control, and off-thread file access. Dynamic submenu queries can contain host names or other owner data and must not be captured by this model.

## Decision

1. **The palette UI crate owns search and learning.** `labonair-command-palette` owns query normalization, ranking, usage aggregation, persistence, and empty-query suggestions. The shell composes providers, handlers, and live data only. No new crate is introduced.
2. **Search terms are owner metadata.** Add optional `search_terms` to `CommandDescriptor` and `SubmenuItem`, with builders. Owners supply useful abbreviations, domain phrases, and alternate user vocabulary. Existing aliases remain supported. Empty metadata preserves current display and registration behavior.
3. **Smart is a palette mode, not a change to the legacy matcher API.** Persist `smart` as the default `PaletteSearchMode` and use a private palette-mode type to select Smart or one of the three manual modes. Keep public `SearchMode`, `Matcher`, and `match_score` as the existing `Contains`, `StartsWith`, and `Fuzzy` API. Settings search continues to use the legacy fuzzy matcher.
4. **Text relevance precedes personalization.** Smart mode tokenizes and normalizes the query, scores title, aliases/search terms, subtitle, and section as separate fields, and uses deterministic match classes: exact title, exact alias/search term, title prefix, title token matches, phrase/field matches, acronym, one-edit typo, fuzzy subsequence, and section/subtitle-only. Complete token coverage outranks partial coverage. Context filtering happens before scoring. Personalization only breaks ties within the same text class and token coverage.
5. **Static submenu items use the Smart ranker; dynamic rows remain owner-ranked.** Owners may provide search terms for static submenu items. Existing query-aware dynamic-row hooks continue to own those rows' query semantics and ordering. The palette does not persist submenu queries or reorder dynamic rows using global history.
6. **Learning uses explicit root choices only.** Record a command ID, optional bounded normalized query, active command context, count, and last-selection time only when the user activates a root command or opens its submenu. Do not learn from highlight, hover, abandoned queries, submenu picks, dynamic rows, or action payloads. The signal means selection, not successful completion.
7. **Learning stays local, bounded, and user-controlled.** Store a versioned `command-palette-learning.json` under the user config directory. Retain at most 500 query associations for 90 days, with a 30-day half-life and context-specific matching. Do not send or log query text. `commandPalettePersonalizeSearch` defaults to `true` and is user-only; disabling it stops learning and learned boosts but leaves existing MRU behavior separate. `Clear Command Palette History` clears both learned data and MRU state. Reads and serialized writes run off the GPUI foreground thread.
8. **Existing user choices remain intact.** New/default settings select `smart`. Persisted `contains`, `startsWith`, and `fuzzy` values keep selecting their existing modes; migration does not rewrite them. The existing recent-file format remains readable and supplies the no-learning fallback.
9. **The search remains synchronous and local.** Prepare normalized search documents when palette data changes and rank on the UI path without debounce or external service calls. Add a release measurement for 500 command documents with a p95 target of 4 ms. Do not add an index or dependency unless measured results require it.
10. **The existing palette and notification surfaces remain canonical.** No permanent shell chrome or feature-local notification is added. The clear-history result uses the existing Notifications registry.

## Consequences

- `CommandDescriptor` and `SubmenuItem` gain additive public fields. Every command owner can improve discovery without depending on palette UI.
- Smart mode changes ranking but not command execution, keybindings, context availability, submenu ownership, or the Settings search API.
- Existing settings that explicitly choose a manual mode retain that behavior. New installations use Smart.
- Local query associations contain potentially personal text. The format is bounded, excluded from project settings and diagnostics, and has an explicit clear action.
- `commandPalettePersonalizeSearch` is stored as a user setting even though it lives in the workspace settings group; it is excluded from the project whitelist.
- Dynamic submenu providers remain responsible for sensitive or specialized search domains.
- Performance remains a measured target until the release benchmark is recorded on the specified macOS host.
