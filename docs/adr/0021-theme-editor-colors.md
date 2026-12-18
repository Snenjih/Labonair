# ADR 0021: Optional syntax, editor and scrollbar theme colors

## Status

Accepted

## Context

Editor syntax and decoration colors derived from UI colors cannot express a theme's own editor palette.

## Decision

1. A theme variant may set `syntax.*`, `editor.*` and `scrollbar.*` color tokens (see `COLOR_TOKENS`).
2. An unset token is derived from the variant's UI colors.
3. Only the default "Labonair" family gets these values from the built-in `Theme`; other themes never inherit them.
4. The editor's `auto` syntax theme reads the `syntax.*` tokens.

## Consequences

- A new editor color needs a token, a derived default and an entry in `COLOR_TOKENS`.
