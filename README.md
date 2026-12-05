# Scupper

[![Checks](https://github.com/fakiolinho/scupper/actions/workflows/checks.yml/badge.svg)](https://github.com/fakiolinho/scupper/actions/workflows/checks.yml) [![Docs](https://img.shields.io/badge/docs-fakiolinho.github.io%2Fscupper-blue)](https://fakiolinho.github.io/scupper/) [![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

Scupper finds dead code and removes it with proof: small, deletion-only, verified change sets that a reviewer can approve in under two minutes.

Scupper is free and open source. It finds dead code in **TypeScript/JavaScript (Vue, Svelte), PHP (Laravel) and Python** with its own analysis engine, written in Rust: tree-sitter for parsing, then Scupper's own indexing, module resolution, framework entry points and whole-graph reachability. See [docs/ENGINE.md](docs/ENGINE.md). It doesn't need your project installed (no `node_modules`, `vendor/` or virtualenv), and it analyses a typical app in under a second.

On top of finding dead code, it does what detectors don't:

- complete removal, including code that only the dead code used;
- build and test verification in a sandbox;
- scoped CI fixers;
- independent reviewers;
- an evidence table in every PR.

Every step runs inside [Jackline](https://github.com/fakiolinho/jackline): each step is a granted tool effect under a budget, journaled before and after it runs, so every scan and fix can be replayed offline and shows exactly what it saw and did.

Scupper is a single Rust binary. Nothing else to install: no Node, PHP or Python, and your project doesn't need its dependencies installed. Docker is only needed to verify removals.

> **Status: M2 done, M4 started (pull requests).** `scupper scan` finds candidates and gives each one a confidence tier; `scupper fix` removes tier A candidates as small, deletion-only change sets in private clones, verifies each one in Docker, and with `--pr` opens a pull request for each. See [docs/PLAN.md](docs/PLAN.md) for the roadmap and the `docs/*-findings.md` files for results on real repositories.

**Documentation: [fakiolinho.github.io/scupper](https://fakiolinho.github.io/scupper/)**

## Quick start

Download a binary for macOS or Linux from the [latest release](https://github.com/fakiolinho/scupper/releases/latest), put `scupper` on your `PATH`, then:

```bash
scupper scan path/to/repo
```

Or install it with cargo (Rust 1.90+): `cargo install --locked scupper`.

```text
Scanned /work/shop-api
  stack: PHP (laravel 10)
  run:   scan-20261205-172045-fb9015  (2.1s; replay with `scupper replay scan-20261205-172045-fb9015`)

310 candidates
                      A     B     C
  method              0     2   260
  property            6     0    29
  enum_member         0     9     4
  all                 6    11   293
  A = no references found, B = one question first, C = keep
```

```bash
scupper report path/to/repo --out dead-code.md     # Markdown report for review
scupper report --run scan-20261205-172045-fb9015   # report on a recorded scan, without rescanning
scupper replay scan-20261205-172045-fb9015         # show a recorded scan again; nothing runs
scupper fix path/to/repo                           # remove tier A, verified, in private clones
scupper scan https://github.com/acme/shop-api      # any command also takes a git URL
scupper engine analyse path/to/repo                # the engine on its own, as JSON
scupper doctor                                     # check git and Docker
```

Useful `scan` options:

- `--json`: every candidate, with its tier, the reasons and all the evidence.
- `--tier A`: show one tier only.
- `--kind method`: show one kind only.
- `--limit 0`: show counts only.

## Removing dead code: `scupper fix`

`scupper fix` scans again, then removes tier A candidates in small change sets:

1. **Plan.** Candidates are grouped by language and area (the first two directories), at most 15 files and 300 lines per set, keeping each file's candidates together.
2. **Edit.** Each set is applied in its own clone under `~/.scupper/fixes/<run>/`. The edit is deterministic and deletion-only: whole files, whole declarations (with their docblock, comments and decorators), or just an `export` keyword, plus imports the removal left unused. Scupper checks that the result is a strict subsequence of the original text, so nothing is ever added or rewritten.
3. **Re-check.** The engine runs again on the edited clone: it must parse cleanly and no longer report the removed code.
4. **Verify.** In Docker, against a baseline of the untouched code: install, then type check, build and tests (TS/JS); lint, `artisan` and PHPUnit or Pest (PHP); compile and pytest (Python). A set passes if every check that passed on the baseline still passes. A failing set can first go to the optional CI fixer (`--fixer`, Claude), which can only restore removed items or delete lines that use removed code; otherwise it's split in half and retried.

Each set ends with a patch file and a pull request description (`prs/<set>.md`: what's removed and why, the checks before and after, replay and undo). Your repository is never written to. `--pr` opens a pull request per verified set (pushing `scupper/<set>` to `origin`, through the GitHub CLI); `--no-verify` skips Docker; `--only <set>` reruns chosen sets.

## What it needs

- **To build:** Rust 1.90 or newer.
- **To run:** git. Docker for `scupper fix` verification.
- **No account or API key**, except for the optional CI fixer (`scupper fix --fixer`), the one part that uses AI: it calls the Claude API, which needs your own key (`ANTHROPIC_API_KEY`) and bills per token. Scanning, reports, removal, verification and pull requests run locally without it.
- **A local checkout or a URL:** every command takes a path or a git URL (`scupper scan https://github.com/acme/shop-api`). URLs are cloned under `~/.scupper/remotes/` with your own git credentials.
- **Your project doesn't need anything installed.** Two things help: with `vendor/` present, PHP members that installed packages call by name (framework hooks, package options) are recognised; and git history makes tier A possible.

Scupper never writes to the repository it scans. Its journal and work directories live in `~/.scupper` (set `SCUPPER_HOME` to move them).

## Candidate kinds

| Kind | TS/JS | PHP | Python |
|---|---|---|---|
| `file` | unreachable files | unreachable files (unused classes) | unreachable modules |
| `export`, `type` | unused exports and types, and exports only used in their own file | — | — |
| `function`, `class`, `variable` | unused non-exported declarations | unused functions and classes in a used file | unused functions and classes |
| `method`, `property`, `constant`, `enum_member` | unused class members | unused members and enum cases | unused methods |
| `dependency`, `dev_dependency` | unused npm packages | unused Composer packages (needs `vendor/`) | unused PyPI packages (pyproject, requirements) |

A candidate is what a detector reports, **not** proof that the code is safe to delete.

## Tiers

Scupper checks the evidence for each candidate and gives it a tier:

| Tier | Meaning | What happens |
|---|---|---|
| **A** | No references of any kind, not framework-wired, older than 30 days | Removed by `scupper fix` |
| **B** | Probably dead, but one question first (the reason says which) | Reported with the question; not removed |
| **C** | Keep: something references it, or it isn't the kind of code we remove | Never touched |

The checks:

- **Text references:** the name searched across the repository's other files, the way code would name it. This is the "grep safety net" from Meta's SCARF. Docs, lockfiles and the candidate's own file don't count.
- **Laravel:**
  - routes in every style, including `'Controller@method'` under a group namespace;
  - naming conventions (`boot*`, `scope*`, accessors, `$redirectTo`, `$casts`, ...);
  - relationships;
  - public properties used as Blade variables.
- **Installed packages:** a member that something in `vendor/` uses by name, such as a framework hook or a package option.
- **Tooling:** test files, tool configs and packages that tools load by name.
- **Git history:** code changed in the last 30 days, or with uncommitted changes, is never tier A.
- **Parse health:** if a file couldn't be parsed cleanly, candidates that depend on it don't go above tier B.

## Configuration (optional)

`scupper.toml` in the repository root:

```toml
[scan]
min_age_days = 30                 # code changed more recently is never tier A

[keep]
symbols = ["App\\Legacy\\*", "src/sdk/**"]   # globs on the symbol or the file: always tier C
marker = "@scupper-keep"          # a comment right above a declaration keeps it
```

## Development

```bash
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

The workspace has two crates: `crates/scupper-engine` (the analysis engine, a library) and `crates/scupper` (the CLI: evidence, tiers, report, journal and fix).

## Contributing

False positives (live code in tier A) are the most valuable reports. See [CONTRIBUTING.md](CONTRIBUTING.md), and [SECURITY.md](SECURITY.md) for security problems.

## License

MIT
