# CLI

```text
scupper [--journal PATH] <command>
```

`--journal` sets the journal file (default `~/.scupper/journal.db`; `SCUPPER_HOME` moves the whole directory). Errors print `error: ...` and exit with status 2.

## Output

| Option | Default | |
|---|---|---|
| `--color auto\|always\|never` | `auto` | Color, the banner and clickable paths: only on a terminal, and not when `NO_COLOR` is set |
| `--style plain\|boxed` | `plain` | Aligned rows, or tables with rounded borders |

While it works, Scupper shows a live progress line on stderr (each step, a count and percentage where there is one, and the time); finished steps stay on screen with their timing. It appears only in a terminal; `SCUPPER_NO_PROGRESS=1` turns it off.

**Clickable paths** (terminals that support hyperlinks: iTerm2, WezTerm, Ghostty, kitty, VS Code, Windows Terminal, GNOME Terminal):

- for a **local repository**, a path opens the file: in VS Code's or Cursor's terminal, the editor at the line; elsewhere, the file itself. Set `SCUPPER_LINK` to choose, for example `SCUPPER_LINK='idea://open?file={path}&line={line}'`;
- for a **repository given by URL**, a path opens the file on its host (GitHub, GitLab, Bitbucket) at the scanned commit and line. `scupper report` puts the same links in the Markdown.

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

Everything a scan found, for review: what to do, then every item in its group (safe to remove, check first, keep) with where it is, when it last changed and why. In a terminal it's formatted like `scan` (tables that fit the width, long questions wrapped, `--style boxed` for borders, clickable paths); written to a file or piped, it's Markdown to share.

| Option | Default | |
|---|---|---|
| `--run ID` | | Report on a recorded scan instead of scanning again |
| `--format auto\|text\|md\|json` | `auto` | `auto`: formatted in a terminal; Markdown for a file or a pipe (JSON for a `.json` file) |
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
