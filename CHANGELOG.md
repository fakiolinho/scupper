# Changelog

All notable changes to Scupper are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [semantic versioning](https://semver.org/). Before 1.0, minor versions may contain breaking changes, always listed under "Breaking".

## [Unreleased]

## [0.4.1] - 2026-12-06

### Fixed

- **The banner comes first**: `scan`, `report` and `fix` show it before they start working, not after the progress steps.

## [0.4.0] - 2026-12-06

A readable report in the terminal, and the full SCUPPER wordmark.

### Changed

- **`scupper report` in a terminal is formatted**, like `scan`: the next steps, then every item in its group (safe to remove, check first, keep) with where, when it last changed and why, in tables that fit the width, with long questions wrapped instead of cut, `--style boxed` and clickable paths. Written to a file or piped, it's Markdown as before. `--format auto|text|md|json`.
- **The banner spells SCUPPER** in half-block capitals, with the version, tagline and docs link beside it.

## [0.3.0] - 2026-12-06

Verification covers PostgreSQL test suites, and plugins for platforms that tests stub keep their hooks.

### Added

- **PostgreSQL for PHP test suites.** Laravel suites on PostgreSQL get a fresh Postgres 16 (with pgvector and the contrib extensions) for every verification run, as MySQL suites already did.

### Fixed

- **Plugins for stubbed platforms.** A class extending a platform class that the project only defines in its tests (a stub of OpenCart's or WordPress's base class) keeps all its members, since the platform calls them by name. Before, a plugin's `uninstall()` could be reported unused.

## [0.2.0] - 2026-12-06

Scupper now tells you what to do with what it finds, works on repositories by URL, and shows its progress.

### Added

- **Clearer output.** `scupper scan` leads with what to do: how many items are safe to remove, how many to check first, how many to keep, and the next command for each. The items are listed by group with why each is unused or the question to answer. A banner, color, `--color auto|always|never` and `--style plain|boxed` (tables with borders).
- **Clickable paths:** to the local file (the editor at the line in VS Code or Cursor; `SCUPPER_LINK` for others) for a local repository, to the file on GitHub, GitLab or Bitbucket at the scanned commit for a repository given by URL. Markdown reports of remote repositories link the same way.
- **Progress:** a live line with each step, counts and time while Scupper works, kept as a list of finished steps with timings.
- **Repositories by URL.** `scan`, `report`, `fix` and `engine analyse` take a git URL as well as a path. Scupper clones it under `~/.scupper/remotes/`, follows the remote's default branch on every run, uses your git credentials without prompting, and installs Composer packages (in Docker) for PHP projects so they count as evidence.

### Changed

- **Releases publish to crates.io through trusted publishing**: the release workflow gets a short-lived token from crates.io for each run, so no registry token is stored. `cargo install --locked scupper` is now the documented way to install with cargo.

## [0.1.0] - 2026-12-06

The first release. Scupper finds dead code in TypeScript/JavaScript (Vue, Svelte, Nuxt, Next), PHP (Laravel) and Python (Django) with its own engine, gives every candidate a confidence tier from the evidence, and removes tier A as small, deletion-only change sets that are re-checked and verified in Docker, optionally opening a pull request for each. One Rust binary; every scan and fix is a journaled, replayable Jackline run.

### Added

- **A database for PHP test suites.** Laravel suites that use MySQL get a fresh `mysql:8.0` container on a private network for every verification run, under the host names and credentials the project's `phpunit.xml` and env files use. Test suites are compared test by test (JUnit), so tests that already fail don't stop the rest from counting.
- **CI fixer (M3, first agent).** `scupper fix --fixer` lets Claude repair a change set that fails verification. It can read and search the clone, restore a removed item, or delete whole lines that mention removed code; it can't write text. The result is proved deletion-only, re-checked by the engine and verified again, or discarded. Spend is capped per set (`--fixer-budget`) and per run (`--fixer-max`), priced from the API's usage, and each fixer run is journaled. Model: Claude Opus 5.5 by default (`--fixer-model`).
- **Pull requests (M4, first part).** `scupper fix --pr` pushes each verified change set to `scupper/<set>` on `origin` and opens a pull request with the GitHub CLI. Every verified set also gets its description in `prs/<set>.md`: what's removed and why each item is dead, the checks before and after, replay and undo. Opening a pull request is journaled as an irreversible step and never overwrites an existing branch.
- **Typed PHP member accesses (E5).** When a receiver's class is certain (`$this`, `self::`, `Foo::`, typed parameters and properties, `new Foo`), a member access reaches only that class's hierarchy, not every member of the same name. Text matches at those call sites no longer count as references to other classes' members. Closures, traits, reassigned variables and names `__call` may forward stay name-based.
- **`scupper fix`** (M2). Tier A candidates become change sets (at most 15 files and 300 lines, by language and area), applied in private clones as deletion-only edits (files, declarations with their docblocks, `export` keywords, then imports the removal left unused), re-checked by the engine, and verified in Docker against a baseline. Failing sets are split in half and retried. `--branches` pushes verified sets.
- **Verification on the project's own runtime:** Node from `.nvmrc`/`engines`, PHP from the locked Laravel version or `require.php`.
- **Documentation site**, contributing guide, security policy, issue and pull request templates.
- **E4:** Unused npm, Composer and Python packages, never removed automatically.
- **E1:** tree-sitter parsing with Scupper's own index, resolution, framework entry points and reachability, for TS/JS (Vue, Svelte), PHP (Laravel) and Python.
- **M1:** Text references, Laravel routes and conventions, `vendor/` references, git age, tiers A/B/C and `scupper report`.
- **M0:** `scupper scan`, the candidate model, journaled runs on Jackline.

### Fixed

- **Laravel:** controllers routed only by laravel/ui's `Auth::routes()` are reachable; before, an app calling it could see them reported as unused.
- **`scupper fix`:** the `node_modules`/`vendor` links in clones could be committed into a patch when `.gitignore` used `node_modules/` (which matches directories only). They're excluded now, and a commit that would add a file is refused.

### Changed

- **Scupper is one Rust binary.** The CLI, evidence, tiers, report and journal moved from Python to Rust, in one Cargo workspace with the engine. Scan results are identical.

### Removed

- The Python package, the knip and PHPStan/shipmonk adapters, `--detectors` and `scupper compare`.

### Known limitations

- **Pre-1.0.** Command-line options, the JSON output and the journal's contents may change between minor versions.
- **The CI fixer (`--fixer`) has only been tested against a scripted model**, not the live Claude API. It's off unless you pass `--fixer`, and its spend is capped.
- **`--pr` has been tested against a local remote**, not on a hosted repository yet.
- **Verification is only as strong as the project's checks.** A front end with no build, type-check or test script is re-checked by the engine only, and says so.
- **Languages:** TypeScript/JavaScript, PHP and Python. Ruby, Java, C and Rust are planned.

[Unreleased]: https://github.com/fakiolinho/scupper/compare/v0.4.1...HEAD
[0.4.1]: https://github.com/fakiolinho/scupper/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/fakiolinho/scupper/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/fakiolinho/scupper/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/fakiolinho/scupper/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/fakiolinho/scupper/releases/tag/v0.1.0
