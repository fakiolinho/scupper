## What this changes

<!-- One or two sentences: what changes for someone using Scupper, and why. Link the issue if there is one (Fixes #123). -->

## Type of change

- [ ] False positive fixed (with a fixture)
- [ ] Bug fix
- [ ] New feature (language, framework, rule)
- [ ] Documentation only
- [ ] Build, CI or tooling

## Safety checklist

Scupper deletes code, so changes to rules and removal get extra scrutiny.

- [ ] Nothing new can reach tier A without evidence that it's dead; new rules err towards B or C.
- [ ] Edits stay deletion-only (the subsequence check still applies to every edited file).
- [ ] Nothing writes to the scanned repository.
- [ ] Fixtures are written from scratch: no code from private projects.

## How it was tested

- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check`
- [ ] Docs build: `uvx --with-requirements docs/requirements.txt mkdocs build --strict` (if docs changed)

## Checklist

- [ ] Tests or fixtures added or updated
- [ ] Documentation updated (`docs/`, and `llms.txt` if the CLI changed)
- [ ] CHANGELOG.md updated under "Unreleased"
