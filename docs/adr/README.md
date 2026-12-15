# Architecture Decision Records

An ADR records one decision that is **true today**. Git history is the archive: there are no superseded, amended, or "update" ADRs in this directory.

## Rules

- **Numbering** is contiguous. Renumbering is allowed only as a deliberate reset that rewrites every citation in the same change. Code and docs may cite `ADR NNNN` only for an ADR that exists (checked by `scripts/lint-repo.py`).
- **Changing a decision** edits the ADR in place, or replaces it with a new ADR that deletes the old file in the same change. Fix every citation in the same change.
- **No chatter.** No `Superseded by`, `Amended by`, `Update (date)`, `Related`, `Deciders`, compatibility/migration tables, "not yet implemented" notes, or implementation notes. Wire formats, constants and file layouts belong in the owning doc (`../host-protocol.md`, `../settings.md`, …), not in an ADR.
- **No duplicates.** A decision lives in exactly one ADR. Others link to it instead of restating it.
- **Verified.** Every crate, symbol, setting key and constant an ADR names exists in the code.
- **Required** before any change to architecture, crate boundaries, permanent shell chrome, persistence/protocol formats, a public contract, or a security boundary (see `../../CLAUDE.md`).

## Format

```markdown
# ADR NNNN: Title

## Status

Accepted

## Context

Why the decision was needed (a few lines).

## Decision

1. Numbered, testable statements of what holds now.

## Consequences

- What this costs or forbids.
```

Keep an ADR under ~60 lines. Record cross-cutting decisions only; feature behavior belongs in the owning doc.
