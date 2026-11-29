# R13-001: Smart, personalized command-palette search

## Status

`✅ Complete` — ADR, implementation, quality gates, and native visual review completed 2026-11-29.

## Owner

- Module: Command Palette.
- Capability-matrix row: [`../../modules.md`](../../modules.md).
- Composition entry point: `labonair-shell` registers command providers and handlers and supplies live palette data. It does not rank results, store learning data, or own search behavior.
- Implementation owner: `labonair-command-palette` owns matching, ranking, personalization, and palette-local storage.

## Goal

Make the command palette a fast, deterministic local search that understands command names and owner-provided search terms, ranks results by textual relevance, and gradually adapts to commands the user explicitly chooses. Search must feel immediate, preserve keyboard-first operation, and work without a model, network request, or background service.

The search must remain useful with no history. Personalization may improve the order of plausible matches, but must never make a weak fuzzy match outrank a stronger textual match or make an unavailable command appear.

## Current behavior

- `SearchMode` supports `Contains`, `StartsWith`, and `Fuzzy`; the current default is `Contains`.
- Root command matching joins the title, section, and aliases into one haystack. Those fields do not have separate weights. Fuzzy mode checks an ordered character subsequence with a consecutive-character bonus and a gap penalty.
- The root list filters by active command context before matching. Its computed rows are cached while query, mode, context, palette data, and recent-list revisions stay unchanged.
- The palette persists a bounded most-recently-used command list. It displays that list only when the root query is empty. A non-empty query does not use command frequency, recent use, or previous query choices in ranking.
- Command aliases are supported by the public descriptor, but only a small number of current commands contribute aliases.
- Static submenu items are matched on title and subtitle. Owner-computed dynamic rows receive the query and are placed before generic submenu matches.
- `settings-ui` also calls the public `match_score` helper for Settings search. Changing its legacy semantics would change another feature's behavior.

Relevant implementation: [`fuzzy.rs`](../../../crates/command-palette/src/fuzzy.rs), [`rows.rs`](../../../crates/command-palette/src/rows.rs), [`view.rs`](../../../crates/command-palette/src/view.rs), [`recent.rs`](../../../crates/command-palette/src/recent.rs), [`CommandDescriptor`](../../../crates/command-palette-core/src/lib.rs), and [`settings-ui/src/search.rs`](../../../crates/settings-ui/src/search.rs).

## Scope

### In scope

- A new `Smart` search mode and a relevance ranker owned by `labonair-command-palette`.
- Explicit search metadata contributed by command and submenu-item owners.
- Query tokenization, field-weighted matching, phrase and word-prefix matches, acronym matching, typo tolerance, and fuzzy fallback.
- Context-aware, local personalization based on a root command that the user explicitly runs or opens.
- Bounded, versioned local persistence for learned usage, with a user setting to disable learning and an owner-controlled way to clear palette history.
- Smart ranking for root commands and static submenu items; owner-computed dynamic rows retain their query-aware behavior.
- Settings defaults, UI descriptions, migrations, docs, tests, and measured performance evidence.

### Out of scope

- Remote search, telemetry, a hosted service, an LLM, embeddings, or a general-purpose search framework.
- Learning from arrow-key highlighting, hover, a typed query that is abandoned, or an action payload.
- Persisting query text from dynamic submenu searches, host names, paths, terminal contents, command arguments, or project identifiers.
- Re-ranking owner-computed dynamic rows without an owner-provided score contract.
- Reworking unrelated Settings search behavior or replacing the command palette's UI layout.
- Adding permanent shell chrome or a new Settings category.

## Contract and ownership decisions

### Public search metadata

Extend the UI-free contracts in `labonair-command-palette-core`:

1. Add `search_terms: Vec<String>` to `CommandDescriptor` and a builder such as `with_search_terms(&[&str])`.
2. Add `search_terms: Vec<String>` to `SubmenuItem` and a corresponding builder.
3. Keep `aliases` as alternate names. Use `search_terms` for abbreviations, domain vocabulary, and common user phrasing that is not itself an alternate display name.
4. Keep metadata optional and additive. Existing providers compile with empty search terms and retain their current display behavior.
5. Do not add feature-specific terms to `labonair-shell`. The capability that owns a command or submenu item supplies its metadata.
6. Audit every current command provider. Add terms where a title omits a common verb, abbreviation, domain phrase, or known alternate name; do not copy title words into the metadata without a search benefit.

### Search implementation

- Add a pure, UI-free matcher/ranker module within `crates/command-palette`; do not add a new crate for a single palette-owned algorithm.
- Prepare normalized search documents when palette data changes. Do not lowercase and rebuild every command haystack for every keystroke.
- Keep `match_score(SearchMode, haystack, needle)` behavior stable for its existing consumers, especially Settings search. The new Smart ranker must use a separate API.
- Filter candidates through their existing context-availability rules before ranking and before applying any personalization.
- Keep dynamic submenu providers query-aware and owner-controlled. Smart matching applies to static `SubmenuItem`s; the owner hook remains responsible for the order and query semantics of its own dynamic rows.

### Architecture decision record

Before code changes, add and accept ADR 0019. It must decide and document:

- The Smart search contract and ranking precedence below.
- The `CommandDescriptor` and `SubmenuItem` search metadata fields.
- The new settings behavior and scope.
- The local learning record, retention, privacy controls, and clear-history behavior.
- Backward compatibility for existing search-mode values and the existing recent-command file.

Update `docs/README.md`, `docs/architecture.md`, `docs/registries.md`, `docs/settings.md`, and `docs/modules.md` only where the accepted ADR changes or adds their contracts. Do not silently change an accepted ADR.

## Query and matching specification

### Normalization

- Preserve the text in the input control; normalize only the search representation.
- Trim leading and trailing whitespace, lowercase Unicode characters, collapse repeated whitespace, and treat punctuation and common separators as token boundaries.
- Keep Unicode letters and numbers. Do not transliterate or translate queries automatically.
- Tokenize the query into terms and retain its normalized phrase for exact-phrase matching and local query association.
- Matching and highlighting must use valid character boundaries; byte offsets must not split UTF-8 characters.

### Searchable fields and field priority

For root commands, search these fields in order of importance:

1. Command title.
2. Owner-provided aliases and search terms.
3. Command section.

For static submenu items:

1. Item title.
2. Owner-provided search terms.
3. Subtitle.
4. Item section or submenu title.

Do not concatenate fields before scoring. A section match can help find a command by its category, but must not receive the same weight as a title match. Keybindings are not searchable in this version; the rendered binding remains the live binding supplied by the keymap owner.

### Match classes

Smart mode ranks candidates using a stable, deterministic tuple. Higher textual quality always precedes personalization:

1. Query exactly equals the normalized full title.
2. Query exactly equals an alias or search term.
3. Query phrase is a title prefix.
4. Every query token matches a title token exactly or by word prefix.
5. Query phrase occurs within the title.
6. Every query token matches across title, aliases, and search terms.
7. Query phrase or token matches an alias or search term.
8. Acronym/initial-letter match.
9. A one-edit typo match for tokens of at least four characters.
10. Ordered fuzzy subsequence match.
11. Subtitle or section-only match.

Within a class, prefer greater query-token coverage, then title over aliases/search terms, then earlier word and character positions, then more consecutive characters. Use original command registration order as the final deterministic tie-break.

All-token matches rank above partial-token matches. If no candidate matches every token, keep candidates matching at least one token and rank them by coverage before match quality; this avoids turning one unknown query word into an empty result list. A candidate with no textual match is excluded.

One-edit matching is a fallback, not a broad spelling engine. Limit it to one insertion, deletion, substitution, or adjacent transposition per query token of four or more characters. Do not fuzzy-match one-character tokens. Fuzzy subsequence matching remains available for longer tokens and is ranked below exact, prefix, token, phrase, acronym, and typo matches.

### Modes and compatibility

- Add `Smart` to the persisted `PaletteSearchMode` and introduce an internal palette-mode enum that contains `Smart` plus the three manual modes.
- Keep the existing public `SearchMode` type as the three-mode legacy matcher API. `match_score` and `Matcher` continue to accept that type, so Settings search does not inherit palette-specific Smart semantics.
- Make Smart the default for new/default settings.
- Keep `Contains`, `StartsWith`, and `Fuzzy` as explicit compatibility modes. Their existing eligibility and ordering behavior remains unchanged, and they do not apply personalization or the new Smart metadata.
- Preserve stored legacy values. Existing `contains`, `startsWith`, and `fuzzy` settings continue to select those modes; do not silently rewrite them to `smart`.
- Update the Settings control and descriptions to list Smart first and explain that the other modes are strict/manual alternatives.
- Update embedded defaults, schema/default tests, settings serialization tests, and settings documentation together.

### Result order and presentation

- In Smart mode, textual match class and token coverage are the primary sort keys. Learned boosts may break ties only within the same textual class and coverage level.
- Personalization must never promote a lower textual class over a higher one. In particular, a frequently chosen fuzzy match cannot outrank an exact title or exact alias match.
- If `commandPaletteGroupSections` is enabled, preserve the globally ranked sequence and insert section separators when the section changes. Grouping must not re-sort by section.
- When text matches the title, highlight the matched title ranges using existing text styling. If a result matches only an alias or search term, keep the existing row title and subtitle; do not show a score, confidence badge, or new explanation chip.
- Keep existing row actions, active-state badges, keybinding display, keyboard selection, `Enter`, `Shift+Enter`, Escape behavior, and wrap-around behavior.
- On an empty root query, show a `Suggested` section only when `commandPaletteShowRecent` is enabled and there are suggestions. Show no more than `commandPaletteHistorySize` suggestions and do not duplicate those commands in the ordinary command list.
- If there is no learned data, use the existing MRU order as the empty-query fallback. If there is neither learned data nor MRU data, show the current command list without an empty suggestion header.
- A non-empty query ranks all available root commands in one list; do not add a separate `Popular` section that could obscure relevance.
- Replace the bare no-results message with a short hint that Escape clears the query. Do not suggest sending the query elsewhere.

## Personalization specification

### Signals

Record a learning event only when a root command row is explicitly activated with Enter or a click, including a root submenu command that is explicitly opened. Do not record arrow-key movement, mere row selection, abandoned queries, submenu item selection, dynamic rows, or owner-action payloads.

At activation, capture:

- Stable command ID (`CommandId::action_name()`).
- Normalized root query, if non-empty and within the storage bounds below.
- Active `CommandContext`, if present.
- Selection count and last-selected timestamp.

The signal means “the user chose this command,” not “the command completed successfully.” Do not claim execution success unless a future typed completion contract provides it.

### Ranking influence

- For non-empty Smart queries, use an exact query-to-command association first, then token-overlap association for normalized queries with Jaccard similarity of at least `0.5`.
- Use a per-command usage prior for empty-query suggestions and as a tie-break among textually equivalent non-empty matches.
- Compute the usage prior from `log2(1 + min(selection_count, 15))` multiplied by exponential recency decay with a 30-day half-life. Cap the combined learned boost at 60 points.
- Apply context-specific history only in the same active context. Context-free history may apply at half strength in any context. History from a different named context contributes no boost.
- Use registration order after all textual and personalization keys so results remain stable across identical snapshots.
- With no history, Smart mode must return the same order every time for the same catalog, query, mode, and context.

The precedence rules above are normative. Numeric constants may be tuned against the fixed relevance fixtures, but tuning must not violate the match-class or context gates.

### Cold start and stale selections

- Search must work immediately without waiting for the history file. Load learning data asynchronously and apply it when it becomes available.
- If a history load reorders rows while the palette is open, keep selection attached to the previously selected stable row key when possible; otherwise clamp to the first valid row. Never allow the same arrow-key index to silently switch to a different command immediately before Enter.
- A query edit continues to select the first ranked row, matching current behavior.
- Filter unavailable commands before both learned ranking and empty-query suggestions.

## Persistence, settings, and privacy

### Settings

- Add `commandPalettePersonalizeSearch: bool`, default `true`, in the command-palette workspace settings group. Its user-facing label is “Personalize search from usage.”
- The learning setting is user-only. Do not add it to the project settings whitelist; query and usage history is one local user profile, not project data.
- Turning personalization off stops writing new learning events and removes learned boosts from ranking. Keep existing learned data dormant so the user can enable personalization again; the explicit clear action removes it.
- The new personalization setting does not change the existing MRU feature. `commandPaletteShowRecent` continues to control whether current recents or learned suggestions are visible.
- Keep `commandPaletteShowRecent` as the visibility control for the empty-query suggestion section.
- Keep `commandPaletteHistorySize` as the maximum visible suggestion count. It does not control retention of the learned dataset.
- Retain the current search-mode project/user scope behavior for the existing field; do not broaden any settings scope as part of this task.

### Local data format

Store learned data in the palette-owned `command-palette-learning.json` under the existing user config directory. Use a versioned document equivalent to:

```json
{
  "version": 1,
  "commands": [
    {
      "id": "search::Toggle",
      "context": "editor",
      "selection_count": 4,
      "last_selected_unix_ms": 1790000000000
    }
  ],
  "queries": [
    {
      "query": "find symbol",
      "id": "editor::GoToSymbol",
      "context": "editor",
      "selection_count": 2,
      "last_selected_unix_ms": 1790000000000
    }
  ]
}
```

Implementation requirements:

- Store stable command IDs and stable context slugs, not enum debug strings or vector indexes.
- Aggregate repeated events by `(command_id, context)` and `(normalized_query, command_id, context)`; saturate counters rather than allowing overflow.
- Do not retain more than 500 query associations. Remove entries older than 90 days and evict the least-recently-selected associations when over the cap.
- Do not store query associations longer than 128 Unicode scalar values or eight tokens. Still update the command-level usage count for a valid explicit selection.
- Keep the existing `command-palette-recent.json` format and loader compatible. It remains the fallback and the source for the existing MRU behavior.
- Missing, malformed, unsupported-version, or partially invalid learning data must degrade to an empty learning model without blocking palette use. Drop associations for command IDs no longer present in the live registry.
- Read and write the file off the GPUI foreground thread. Serialize writes through one owner-controlled writer or revision-guarded queue so an older queued save cannot overwrite a newer save or a clear operation. Write through a temporary file and atomic replacement where supported.
- Do not log query text, serialize it into Settings, include it in notifications, or send it through telemetry or network requests.

### Clear-history action

- Add a stable palette-owned command named `Clear Command Palette History` under the existing Settings command section, with action name `command_palette::ClearHistory`. It clears the learned JSON file and the existing MRU list, including their in-memory state.
- Do not record the clear command itself as usage. A clear followed by a queued older save must not recreate cleared data.
- Route any success/failure message through the existing Notifications registry. Do not add an inline toast, palette-only notification surface, or shell-owned search logic.
- The action is available whether learning is enabled or disabled. Disabling learning alone does not delete stored history.

## Performance requirements

- Matching and ranking remain CPU-only and synchronous for immediate keyboard feedback. Do not debounce keystrokes or wait on disk/network/model work.
- Normalize and prepare command/item search documents when palette data or metadata revisions change; normalize a query once per query update.
- Reuse scratch storage while scoring candidates. Avoid per-candidate normalization allocations in the keystroke path.
- Keep the existing rows cache and include search-data and learning revisions in its key.
- Keep learning-file I/O off the foreground thread. The palette remains usable while the file is loading or saving.
- Add a reproducible release-mode measurement over 500 root command documents and representative short, multi-token, acronym, and typo queries. Target p95 rank time is at most 4 ms on Apple Silicon; record the machine, OS, build profile, catalog size, and p50/p95. This is a target, not a verified claim until measured.
- Do not add a trie, trigram index, async ranking pipeline, or new search dependency unless measurement shows the prepared linear scan misses the target. If a new dependency is needed for Unicode normalization or edit distance, document why and run the crate-graph verifier.

## Contracts and dependencies

- Public domain values: `CommandDescriptor` and `SubmenuItem` in `labonair-command-palette-core`; persisted `PaletteSearchMode` and `WorkspaceContent` in `labonair-settings-content`.
- Search engine and persistent model: private modules in `labonair-command-palette`.
- Registry contributions: command owners contribute search terms with their descriptors; the palette owner contributes the history-clear command and its handler using stable IDs.
- UI surface: existing command palette and General → Command Palette Settings section. Reuse `labonair-ui-kit` controls and existing row/list components.
- New crate edges: none expected. Any edge change needs a crate-graph reason and verifier update.
- `match_score` compatibility: keep its public legacy behavior because Settings search imports it. Add a regression test proving Settings continues to use the legacy fuzzy matcher.
- Search metadata and persistence are public-contract/storage changes; ADR 0019 must be accepted before implementation.

## Implementation plan

### F0 — ADR and documentation contract

1. Add ADR 0019 covering the decisions in “Architecture decision record.” → verify: ADR uses the repository template, status is Accepted before code starts, and all indexes/links are consistent.
2. Add the Smart mode and search-term contract to the relevant normative docs. → verify: `docs/README.md`, `docs/architecture.md`, `docs/registries.md`, `docs/settings.md`, and `docs/modules.md` agree with the ADR and this task.

### F1 — Search metadata and pure ranker

1. Extend `CommandDescriptor` and `SubmenuItem` with additive owner-provided search terms. Adapt descriptors into palette search documents. → verify: core contract tests cover empty metadata and populated metadata.
2. Implement normalized query parsing, field-aware Smart matching, token coverage, typo/acronym/fuzzy fallback, deterministic tie-breaking, and matched-title ranges in a pure palette module. → verify: fixed fixtures assert the complete ranking order and Unicode-safe ranges.
3. Add persisted Smart and the internal runtime palette-mode type while preserving the public legacy `SearchMode`, `Matcher`, and `match_score` APIs. → verify: existing mode behavior and the Settings search consumer remain unchanged.
4. Apply Smart ranking to root commands and static submenu snapshots; preserve owner-controlled dynamic-row ordering. → verify: context filters, custom sections, dynamic rows, and current root/submenu behavior have focused tests.

### F2 — Local usage model and storage

1. Add a pure personalization model with command counts, query associations, context matching, 30-day decay, caps, and stale-entry cleanup. → verify: tests cover cold start, explicit selection only, query affinity, tie-only boosts, context isolation, decay, saturation, and caps.
2. Add versioned local load/save with corruption handling and ordered asynchronous writes. → verify: round-trip, unknown IDs, malformed/unsupported data, stale writes, and clear-vs-save races are covered; file access stays off the foreground executor.
3. Preserve and load the old MRU list as the no-learning fallback. → verify: an existing `command-palette-recent.json` resolves owner IDs as before and appears when no learned model exists.

### F3 — Settings, UI, and command integration

1. Add Smart and `commandPalettePersonalizeSearch` to settings content, defaults, schema UI, descriptions, and validation. Keep the personalization setting user-only and preserve existing manual mode values. → verify: defaults, JSON round-trip, legacy migration, reset, and project-scope whitelist tests.
2. Integrate query and command events at explicit root activation. Preserve stable selected-row identity if async learning data changes result order. → verify: keyboard and mouse activation record once; highlight, abandoned search, submenu item, and dynamic action do not record.
3. Add the palette-owned clear-history command and connect feedback to Notifications. → verify: clearing updates disk and memory, does not re-add its own event, and a queued save cannot restore old history.
4. Present empty-query suggestions with existing palette rows, keep ordinary results globally ranked, and preserve keyboard behavior. → verify: Settings toggles, history size, context filtering, no duplicates, no-results hint, and manual modes.

### F4 — Performance, docs, and acceptance

1. Add a reproducible release-mode rank benchmark and record p50/p95 on a graphical macOS host. → verify: 500-command workload meets the 4 ms p95 target or the task records a measured, justified adjustment before adding an index. **Measured 2026-11-29:** MacBook Air Apple M4 (Mac16,13), macOS 26.7.1, Rust 1.95.0, synthetic 500 prepared documents, 200 samples: p50 97 µs, p95 170 µs.
2. Update the Settings descriptions, module ownership matrix, command registry docs, performance budget, and task index. → verify: docs agree with the final implementation; no private query data appears in logs or diagnostics.
3. Run the Rust quality gates and a native visual check of the running Rust app. → verify: formatting, workspace check, clippy, workspace tests, crate-dependency check, and screenshots/notes for empty, learned, typed, no-results, grouped, and clear-history states.

**Native visual review, 2026-11-29:** ran `cargo run -p labonair`; reviewed empty-query suggestions, learned suggestions after explicit command activation, typed Smart matches and highlights, no-results hint, grouped sections, and the post-clear empty-history state. The review temporarily changed the local Smart/grouping preferences and command history; all three files were restored byte-for-byte afterward. Screenshots were kept under `/tmp` and contain local workspace data.

## Acceptance criteria

- [x] ADR 0019 is accepted before implementation and its governed docs and links are current.
- [x] New/default settings select Smart; explicit existing `contains`, `startsWith`, and `fuzzy` values retain their behavior.
- [x] Root and static submenu search use separate weighted fields, complete-token coverage, deterministic tiers, and useful acronym/typo/fuzzy fallback.
- [x] Owner-provided search terms are optional and do not change visible command labels.
- [x] Exact and stronger textual matches always outrank weaker matches regardless of usage history.
- [x] Personalization records only explicit root command choices, uses context and time decay, and never revives unavailable commands.
- [x] Empty-query suggestions use learned counts and recency, fall back to existing MRU, respect the current visibility/count settings, and do not duplicate ordinary rows.
- [x] Users can disable new learning and clear both learned data and palette recents. No query text leaves the local config directory.
- [x] `match_score` and Settings fuzzy search retain their existing behavior.
- [x] Palette search never waits for file I/O and meets the recorded performance target or has a measured, documented budget adjustment.
- [x] Dynamic rows remain owner-ranked; shell remains a composition root and owns no search algorithm or learning state.
- [x] New controls use `labonair-ui-kit`; status and errors use the existing Notifications registry.
- [x] Focused search, settings, persistence, and UI tests pass.
- [x] `cargo fmt --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/check-crate-deps.sh`, and `git diff --check` pass.
- [x] Native visual verification uses the Rust app launched with `cargo run -p labonair` or an explicit Rust binary path; the legacy Tauri app is not launched.

## Notes and follow-ups

- `commandPaletteHistorySize` continues to mean the number of visible empty-query suggestions. Learning retention remains an internal bounded policy, not another user-facing tuning control.
- This task does not change the separate Settings search matcher, even though it currently reuses the palette's exported legacy `match_score` helper.
