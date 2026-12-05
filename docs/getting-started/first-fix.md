# Your first fix

`scupper fix` removes tier A candidates. It never touches your repository: it works in private clones and ends with one patch per change set.

```bash
scupper fix path/to/repo
```

```text
Fixed /work/shop-api at 3f2a91c0d4 (scan scan-20261205-174512-1a2b3c, run fix-20261205-174512-4d5e6f, 9m 12s)
  work: /home/you/.scupper/fixes/fix-20261205-174512-4d5e6f

  ✔ php-app-http-1: verified (php php-lint, php artisan-boot)
      14 removed; 8 files changed, 279 deletions(-)
      patch: /home/you/.scupper/fixes/fix-20261205-174512-4d5e6f/patches/php-app-http-1.patch

  ✔ php-app-mail: verified (php php-lint, php artisan-boot)
      4 removed; 4 files changed, 158 deletions(-)
      patch: ...
```

## What happened

1. **Scan.** A fresh scan of the current commit.
2. **Plan.** Tier A candidates became change sets, by language and area: `php-app-http-1` is the first set of PHP code under `app/Http`.
3. **Edit.** Each set was applied in its own clone, as deletions only.
4. **Re-check.** The engine ran again on each clone: no parse errors, and the removed code is gone from its results.
5. **Verify.** Each clone was installed, linted, type-checked, built and tested in Docker, and compared with the same checks on the untouched code.

Read more in [Removal](../concepts/removal.md) and [Verification](../concepts/verification.md).

## Applying a patch

Review it, then apply it to a branch of your own:

```bash
git switch -c remove-dead-http-code
git apply ~/.scupper/fixes/fix-20261205-174512-4d5e6f/patches/php-app-http-1.patch
```

## Options

| Option | What it does |
|---|---|
| `--no-verify` | Skip Docker. Edits are still deletion-only and re-checked by the engine. |
| `--fixer` | Let the CI fixer (Claude) try to repair sets that fail verification; it can only restore removed items or delete lines that use removed code. Needs your own Claude API key (`ANTHROPIC_API_KEY`), billed per token; nothing else in Scupper does. `--fixer-model`, `--fixer-budget` (per set, default $0.50) and `--fixer-max` (per run, default $5) tune it. |
| `--only <set>` | Only these change sets (repeatable), by name from an earlier run. |
| `--max-files <n>` | At most `n` files per change set (default 15). |
| `--pr` | Open a pull request for each verified set: push `scupper/<set>` to the `origin` remote, then `gh pr create` against the current branch. Needs the [GitHub CLI](https://cli.github.com), signed in. |
| `--branches` | Push each verified set to a local `scupper/<set>` branch instead. |
| `--json` | Everything as JSON, including each set's baseline and checks. |

## Pull requests

Every verified set gets a pull request description in `prs/<set>.md`, whether or not you open it: what's removed and why each item is dead, the checks before and after, how to replay the analysis and how to undo. Read one before using `--pr`.

```bash
scupper fix path/to/repo --pr
```

!!! warning "`--pr` publishes"
    `--pr` pushes branches to your remote and opens pull requests: the one step that changes something outside your machine. Each is journaled as an irreversible effect, only verified sets get one, and an existing `scupper/<set>` branch is never overwritten.
