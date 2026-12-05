# CLI

```text
scupper [--journal PATH] <command>
```

`--journal` sets the journal file (default `~/.scupper/journal.db`; `SCUPPER_HOME` moves the whole directory). Errors print `error: ...` and exit with status 2.

## Repositories by URL

Every command that takes a `PATH` also takes a git URL (`https://...`, `git@host:owner/repo`, `ssh://...`):

```bash
scupper scan https://github.com/acme/shop-api
scupper fix git@github.com:acme/shop-api.git --pr
```

Scupper keeps its own clone under `~/.scupper/remotes/<host>/<owner>/<repo>` and brings it up to date with the remote's default branch on every run; your own checkouts aren't involved. Private repositories use your git credentials (an SSH key, or `gh auth setup-git` for HTTPS); git never prompts. PHP projects get `composer install` (in Docker) in that clone, so installed packages count as evidence.

## `scupper scan [PATH]`

Find dead-code candidates and give each a tier. `PATH` defaults to the current directory.

| Option | Default | |
|---|---|---|
| `--json` | | Everything as JSON: see [JSON output](json-output.md) |
| `--limit N` | 25 | Candidates to list; 0 for counts only |
| `--kind KIND` | | Only this kind (repeatable): see [Candidate kinds](candidate-kinds.md) |
| `--tier A\|B\|C` | | Only this tier (repeatable) |

## `scupper report [PATH]`

A report for review.

| Option | Default | |
|---|---|---|
| `--run ID` | | Report on a recorded scan instead of scanning again |
| `--format md\|json` | `md` | |
| `--out FILE` | stdout | |

## `scupper replay RUN_ID`

Show a recorded scan again. Nothing runs; every step's recorded result is reused. Takes the same `--json`, `--limit`, `--kind` and `--tier` options as `scan`.

## `scupper fix [PATH]`

Remove tier A dead code as deletion-only, verified change sets, in private clones. See [Removal](../concepts/removal.md).

| Option | Default | |
|---|---|---|
| `--no-verify` | | Skip Docker verification |
| `--pr` | | Open a pull request per verified set (pushes `scupper/<set>` to `origin`; needs `gh`) |
| `--branches` | | Push each verified set to a local `scupper/<set>` branch |
| `--fixer` | | Let the CI fixer repair sets that fail verification (needs `ANTHROPIC_API_KEY`) |
| `--fixer-model M` | `claude-opus-5-5` | The fixer's model |
| `--fixer-budget USD` | 0.5 | Most the fixer may spend on one change set |
| `--fixer-max USD` | 5 | Most the fixer may spend in the run |
| `--only SET` | | Only these change sets (repeatable) |
| `--max-files N` | 15 | Most files per change set |
| `--json` | | Machine-readable output |

## `scupper engine`

The engine on its own, printing JSON.

- `scupper engine analyse PATH`: candidates, statistics and warnings.
- `scupper engine unused-imports PATH`: import statements none of whose names are used.

## `scupper doctor`

Check that git and Docker are available, and show where the journal is.
