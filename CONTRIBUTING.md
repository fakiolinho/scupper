# Contributing to Scupper

Thanks for helping. Scupper deletes code, so people need to trust it. That shapes how we work: precision before recall, every rule has a test fixture, and nothing makes removal less safe by accident.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to help

- **Report a false positive**: live code in tier A. It's the most valuable report. Use the [false positive template](https://github.com/fakiolinho/scupper/issues/new?template=false_positive.yml).
- **Report a bug** with a minimal reproduction.
- **Report a security problem privately.** See [SECURITY.md](SECURITY.md).
- **Improve the docs.** If something confused you, it will confuse the next person.
- **Propose a feature** in an issue before writing a large change.

## Set up

You need Rust (stable, 1.85 or newer). Docker is only needed for verification.

```bash
git clone https://github.com/fakiolinho/scupper && cd scupper
cargo build
cargo test --workspace
```

## Layout

- `crates/scupper-engine`: the analysis engine (parse, index, resolve, reach).
- `crates/scupper`: the CLI, evidence, tiers, report, journal and `fix`.
- `tests/fixtures/engine/{ts,php,py}`: small projects with planted dead and live code.
- `docs/`: the documentation site.

## Rules for changes

- **A false positive becomes a general rule, with a fixture.** Add the live code that was misreported to a fixture and assert it isn't tier A. No special cases for one project.
- **Removal stays deletion-only.** Anything that edits files must pass the subsequence check.
- **No third-party detectors at runtime.** tree-sitter is for parsing only.
- **No client code in the repository.** Fixtures are written from scratch.

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For docs changes:

```bash
uvx --with-requirements docs/requirements.txt mkdocs build --strict
```

Add an entry to `CHANGELOG.md` under "Unreleased" for anything a user would notice.
