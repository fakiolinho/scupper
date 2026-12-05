# M2 findings: removal on real repositories

`scupper fix` was run on 5 December 2026 against the design-partner repositories from [M1](M1-findings.md). Repositories are named by stack only. Every run worked in private clones; no repository was written to, and no branch was pushed.

| Repository | Stack | Tier A | Change sets | Removed and verified | Failed | Unverifiable | Lines deleted | Evidence | Run time |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| API 1 | Laravel 10 | 23 | 6 | 23 | 0 | 0 | 853 | `php-lint` | 2 min |
| API 2 | Laravel 8 + Vue | 29 | 11 | 26 | 0 | 3 | 1,583 | `php-lint`, `artisan-boot` | 5 min |
| Admin | Vue 2 (Vue CLI 4) | 16 | 5 (9 after splits) | 14 | 2 | 0 | 806 | `build` | 48 min |
| Shop 1 | Nuxt 4 | 0 | — | — | — | — | — | — | — |
| Shop 2 | Nuxt 2 | 6 | 3 | 6 | 0 | 0 | 111 | `test` (Jest) | 7 min |

Across the five repositories: **74 tier A candidates, 69 removed and verified by at least one check, 2 held back by verification, 3 re-checked by the engine only.**

**Every edit was deletion-only and passed the engine re-check:** no parse errors, and the removed code was gone from the engine's results. No set changed behaviour that a check could see.

## What verification caught

**Admin: a lint rule that only fires after removal.** One set removed two unused exports from a constants file, leaving it with a single named export. The project's ESLint config has `import/prefer-default-export`, which runs as part of its build, so the build failed. Scupper split the set in half, and again, until the two removals were isolated; the other 14 removals in the area were verified on their own.

The removed code was dead. The failure is a style rule reacting to what's left, which is the kind of failure the planned CI fixer (M3) is for: here, the fix is to make the remaining export the default, or to disable the rule for the file. Without an agent, those two removals stay out.

## What verification couldn't prove

- **Tests that need a database.** Both APIs' test suites need MySQL, so they fail on the untouched code too and can't count either way. In-memory SQLite doesn't help, because the migrations use MySQL-specific SQL. A database sidecar for verification is a follow-up.
- **Routes that need secrets.** `php artisan route:list` fails on API 2's untouched code, because a service needs an API key at construction. That's why booting (`artisan-boot`) and listing routes (`artisan-routes`) are separate checks: booting still counts.
- **A blocked package.** API 1's Composer install fails because Packagist blocks one locked package version, flagged as malicious. Scupper doesn't work around a registry block, so API 1 is verified by `php-lint` only. The package was also one of E4's unused dependencies.
- **A build that already fails.** Shop 2's `build` fails on the untouched code, so it can't count either way; its Jest suite passes and proved all three sets.
- **No scripts.** API 2's bundled Vue front end has no build, type-check or test script, so its three sets are re-checked by the engine only, and say so.

## Bugs found and fixed

| Problem | Fix |
|---|---|
| Checks ran on the newest PHP, so a Laravel 8 application couldn't boot for reasons unrelated to the edit | Install in `composer:2`, then run the checks on `php:<version>-cli`, chosen from the locked Laravel version or `require.php` |
| The `node_modules` link (added to clones so the engine sees installed packages) was committed into patches on repositories whose `.gitignore` says `node_modules/`, which matches directories only | The links go in `.git/info/exclude`, and a commit that would add any file is refused |
| Large test suites hit PHP's 128 MB memory limit | Tests run with `memory_limit=-1` |
| (Found while reviewing removals) controllers routed only by laravel/ui's `Auth::routes()` would look unused in an app that calls it. Neither API does, so no removal was wrong | When a route file calls `Auth::routes()`, `app/Http/Controllers/Auth/` is an entry point; covered by the PHP fixture |

## Timing

Verification dominates. A Laravel set takes 20 to 60 seconds (a Composer install from a warm cache, lint, boot). A Vue CLI 4 build takes about 5 minutes, so the admin panel's 9 sets, including the splits, took 48 minutes. Running sets in parallel is a follow-up.

## Next

- **M3:** pull requests from verified change sets, with the evidence table and a replay link.
- **CI fixer** for failures like the lint rule above, under a Jackline budget.
- **Database sidecar** (MySQL or Postgres) so test suites can count.
