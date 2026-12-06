# Troubleshooting

## `error: not a directory`

The path doesn't exist, or isn't a directory. `scupper scan` takes the repository root.

## Every candidate is tier B with "no git history"

The repository has no history, or it's a shallow clone. Run `git fetch --unshallow`, or in CI use `fetch-depth: 0`.

## `docker isn't available`

`scupper fix` needs a running Docker daemon to verify. Start Docker, or use `--no-verify`. `scupper doctor` shows what's missing.

## A set is "unverified: the baseline had no passing checks"

None of the checks passed on the untouched code either, so there's nothing to compare with. Look at the baseline's `log_tail` in `scupper fix --json`. Common causes: an install that fails (a private registry, a package blocked by the registry), or a project whose tests and build need services or secrets.

## A set is "unverified: the project defines no build, type-check or test commands"

The project has no `typecheck`, `build` or `test` scripts. The engine's re-check (no parse errors, the code is gone) still passed. Add a build or test script to get full verification.

## Composer install fails on a package

Packagist can block package versions that are flagged as malicious, and Composer then refuses the lockfile. Scupper doesn't work around this. Update or remove the package; lint-level verification still runs meanwhile.

## A live symbol is marked safe to remove (tier A)

Keep it with `@scupper-keep` and [report a false positive](guides/false-positives.md).
