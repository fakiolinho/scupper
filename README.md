# Scupper

[![Checks](https://github.com/fakiolinho/scupper/actions/workflows/checks.yml/badge.svg)](https://github.com/fakiolinho/scupper/actions/workflows/checks.yml) [![crates.io](https://img.shields.io/crates/v/scupper.svg)](https://crates.io/crates/scupper) [![Release](https://img.shields.io/github/v/release/fakiolinho/scupper)](https://github.com/fakiolinho/scupper/releases/latest) [![Docs](https://img.shields.io/badge/docs-fakiolinho.github.io%2Fscupper-blue)](https://fakiolinho.github.io/scupper/) [![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

**Scupper finds dead code and removes it with proof.** It tells you what's safe to delete, what to check first and what to keep, then removes the safe part in small, deletion-only change sets, each one checked to still build and pass its tests before you see it.

- **Its own engine** for **TypeScript/JavaScript** (Vue, Svelte, Nuxt, Next), **PHP** (Laravel) and **Python** (Django): tree-sitter for parsing, then Scupper's own indexing, module resolution, framework entry points and whole-graph reachability. Your project doesn't need its dependencies installed, and a 500k-line app scans in seconds.
- **Evidence, not guesses.** Every candidate is checked for text references, framework wiring (routes, conventions), installed packages that call it by name, and recent changes.
- **Deletion-only, verified removal.** Edits only ever delete, and Scupper proves it. Each change set is built and tested in Docker (with a MySQL or Postgres when the tests need one) and compared with the untouched code.
- **Nothing touches your repository.** Scupper works in private clones and gives you patches, or pull requests if you ask.
- **A single binary, free and open source (MIT).** Every run is journaled with [Jackline](https://github.com/fakiolinho/jackline) and can be replayed.

**Documentation: [fakiolinho.github.io/scupper](https://fakiolinho.github.io/scupper/)**

## Install

```bash
cargo install --locked scupper        # Rust 1.90+
```

Or download a binary for macOS or Linux from the [latest release](https://github.com/fakiolinho/scupper/releases/latest). You also need **git**, and **Docker** for `scupper fix`.

## Quick start

Scan a local repository, or one by URL (Scupper clones it under `~/.scupper/remotes/`):

```bash
scupper scan path/to/repo
scupper scan https://github.com/acme/shop-api
```

It tells you what to do:

```text
  88 things look unused

    14  safe to remove   nothing refers to them, unchanged for a while
    43  check first      probably unused: one question each (below)
    31  keep             something still uses them: nothing to do

  Next
  1. scupper fix https://github.com/acme/shop-api
     removes the 14 safe item(s) in a private copy, checks the code still builds and passes its
     tests, and gives you patches to apply. Your repository isn't touched.
  2. scupper report https://github.com/acme/shop-api --out dead-code.md
     a report to review the 43 to check: each has its question.
```

Then the counts by kind, and the items to act on, with clickable paths to each file.

| Group | What it means | What to do |
|---|---|---|
| **Safe to remove** | No references of any kind, not framework-wired, unchanged for 30 days | Run `scupper fix`: it removes them and proves the code still works |
| **Check first** | Probably unused, with one question (recently changed? an enum value stored in a database? a dependency a tool loads?) | Decide: delete it yourself, or add `@scupper-keep` above it |
| **Keep** | Something still refers to it | Nothing |

## Remove: `scupper fix`

```bash
scupper fix path/to/repo
```

1. **Plan:** the safe items are grouped into small change sets by area, at most 15 files and 300 lines each.
2. **Edit:** each set is applied in its own clone. Whole files, declarations (with their docblocks and decorators) or `export` keywords are deleted, then the imports that only they used. Scupper proves each edited file is the original with text taken out.
3. **Re-check:** the engine runs again. Nothing it removed may still be referenced, and nothing may fail to parse.
4. **Verify:** in Docker, against the same checks on the untouched code. That means type check, build and tests for TS/JS; lint, `artisan` and PHPUnit or Pest, compared test by test, for PHP; compile and pytest for Python. A set passes if nothing that passed before fails now.

You get a patch and a ready-to-post pull request description per set, under `~/.scupper/fixes/<run>/`. A set that fails is split and retried, so one bad item doesn't block the rest.

| Option | |
|---|---|
| `--pr` | Open a pull request per verified set (pushes `scupper/<set>` to `origin`; needs the GitHub CLI) |
| `--fixer` | Let the CI fixer (Claude) repair a set that fails: it can only restore items or delete lines that use removed code. **The only part that needs an API key** (`ANTHROPIC_API_KEY`) |
| `--no-verify` | Skip Docker (edits are still deletion-only and re-checked) |
| `--only <set>` | Rerun chosen sets |

## Review: `scupper report`

```bash
scupper report path/to/repo --style boxed        # in the terminal: every item, in tables
scupper report path/to/repo --out dead-code.md   # Markdown, to share
```

Every item in its group, with where it is, when it last changed and why. For a repository given by URL, paths link to the file on GitHub, GitLab or Bitbucket at the scanned commit.

## Output

- `--style plain|boxed`: aligned rows, or tables with borders.
- `--color auto|always|never`: color and clickable paths, only on a terminal (and not with `NO_COLOR`).
- `--json`: everything, with all the evidence, for scripts.
- A live progress line shows each step while Scupper works.

## Keep something

Add a comment right above it:

```php
/** @scupper-keep called by the payment provider's webhook by name */
public function handleRefund(array $payload): void
```

Or keep patterns in `scupper.toml`:

```toml
[scan]
min_age_days = 30                              # code changed more recently is never "safe to remove"

[keep]
symbols = ["App\\Legacy\\*", "src/sdk/*"]      # always kept
marker = "@scupper-keep"
```

## Commands

```bash
scupper scan [PATH|URL]      # what's unused, and what to do
scupper report [PATH|URL]    # every item, for review (terminal, Markdown or JSON)
scupper fix [PATH|URL]       # remove the safe items, verified, as patches (or --pr)
scupper replay RUN_ID        # show a recorded scan again; nothing runs
scupper engine analyse PATH  # the engine on its own, as JSON
scupper doctor               # check git and Docker
```

## Development

```bash
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

Two crates: `crates/scupper-engine` (the analysis engine, a library) and `crates/scupper` (the CLI). See [CONTRIBUTING.md](CONTRIBUTING.md). False positives (live code marked safe to remove) are the most valuable reports. Security problems go privately, see [SECURITY.md](SECURITY.md).

## License

MIT
