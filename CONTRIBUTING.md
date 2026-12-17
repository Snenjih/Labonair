# Contributing to Labonair

Labonair is maintained by one person with a clear product direction. That makes
some contributions very easy to merge and others unlikely to land.

## What to open

- **Bugs:** open an issue with the matching template.
- **Small fixes:** open a pull request directly.
- **Features or larger changes:** start a [discussion](https://github.com/Snenjih/Labonair/discussions)
  first. Check [docs/product.md](docs/product.md) for what Labonair deliberately is not.
- **Vulnerabilities:** never in public. See [SECURITY.md](SECURITY.md).

## Setup

See [Build from source](README.md#build-from-source), then run the same gate CI runs:

```sh
cargo install cargo-machete --version 0.9.2 --locked
scripts/check.sh
```

## Rules for code

- One capability has one owning crate. Find yours in [docs/modules.md](docs/modules.md).
- UI controls come from `labonair-ui-kit`; no feature-local buttons, menus or inputs.
- Never block the GPUI foreground thread with I/O.
- No `unwrap()` for errors that can happen at runtime.
- Changes to architecture, crate boundaries, formats or security boundaries need
  an [ADR](docs/adr/README.md).
- A fixed class of bug gets a test or lint so it cannot return
  ([docs/lint-rules.md](docs/lint-rules.md)).
- Code, comments and docs are in English.

## Pull requests

- One topic per pull request.
- PRs are squash-merged and **the PR title becomes the changelog entry**. Write it
  as a [Conventional Commit](https://www.conventionalcommits.org):
  `feat(sftp): resume interrupted uploads`, `fix(terminal): keep scrollback on resize`.
  `feat`, `fix` and `perf` appear in the changelog; `chore`, `ci`, `docs`, `test`,
  `build`, `style` and `refactor` do not.
- UI changes need a screenshot or recording.
- AI-assisted contributions are fine. You are responsible for understanding and
  testing what you submit.

## License

By contributing, you agree that your contribution is licensed under
GPL-3.0-or-later with the [additional terms](ADDITIONAL-TERMS.md), like the rest
of the project.
