# Changelog

All notable changes to Scupper are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [semantic versioning](https://semver.org/). Before 1.0, minor versions may contain breaking changes, always listed under "Breaking".

## [Unreleased]

### Added

- **A database for PHP test suites.** Laravel suites that use MySQL get a fresh `mysql:8.0` container on a private network for every verification run, under the host names and credentials the project's `phpunit.xml` and env files use. Test suites are compared test by test (JUnit), so tests that already fail don't stop the rest from counting.
- **CI fixer (M3, first agent).** `scupper fix --fixer` lets Claude repair a change set that fails verification. It can read and search the clone, restore a removed item, or delete whole lines that mention removed code; it can't write text. The result is proved deletion-only, re-checked by the engine and verified again, or discarded. Spend is capped per set (`--fixer-budget`) and per run (`--fixer-max`), priced from the API's usage, and each fixer run is journaled. Model: Claude Opus 5.5 by default (`--fixer-model`).

- **Pull requests (M4, first part).** `scupper fix --pr` pushes each verified change set to `scupper/<set>` on `origin` and opens a pull request with the GitHub CLI. Every verified set also gets its description in `prs/<set>.md`: what's removed and why each item is dead, the checks before and after, replay and undo. Opening a pull request is journaled as an irreversible step and never overwrites an existing branch.
- **Typed PHP member accesses (E5).** When a receiver's class is certain (`$this`, `self::`, `Foo::`, typed parameters and properties, `new Foo`), a member access reaches only that class's hierarchy, not every member of the same name. Text matches at those call sites no longer count as references to other classes' members. Closures, traits, reassigned variables and names `__call` may forward stay name-based.

- **`scupper fix`** (M2). Tier A candidates become change sets (at most 15 files and 300 lines, by language and area), applied in private clones as deletion-only edits (files, declarations with their docblocks, `export` keywords, then imports the removal left unused), re-checked by the engine, and verified in Docker against a baseline. Failing sets are split in half and retried. `--branches` pushes verified sets.
- **Verification on the project's own runtime:** Node from `.nvmrc`/`engines`, PHP from the locked Laravel version or `require.php`.
- **Documentation site**, contributing guide, security policy, issue and pull request templates.

### Fixed

- **Laravel:** controllers routed only by laravel/ui's `Auth::routes()` are reachable; before, an app calling it could see them reported as unused.
- **`scupper fix`:** the `node_modules`/`vendor` links in clones could be committed into a patch when `.gitignore` used `node_modules/` (which matches directories only). They're excluded now, and a commit that would add a file is refused.

### Changed

- **Scupper is one Rust binary.** The CLI, evidence, tiers, report and journal moved from Python to Rust, in one Cargo workspace with the engine. Scan results are identical.

### Removed

- The Python package, the knip and PHPStan/shipmonk adapters, `--detectors` and `scupper compare`.

## E4: unused dependencies

- Unused npm, Composer and Python packages, never removed automatically.

## E1: Scupper's own engine

- tree-sitter parsing with Scupper's own index, resolution, framework entry points and reachability, for TS/JS (Vue, Svelte), PHP (Laravel) and Python.

## M1: evidence and tiers

- Text references, Laravel routes and conventions, `vendor/` references, git age, tiers A/B/C and `scupper report`.

## M0: skeleton

- `scupper scan`, the candidate model, journaled runs on Jackline.
