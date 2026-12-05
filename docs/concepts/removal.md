# Removal

`scupper fix` turns tier A candidates into small, deletion-only change sets.

## Change sets

Candidates are grouped by language and **area**, the first two directories of the path (`app/Http`, `src/components`). Each set has at most 15 files and 300 lines; bigger groups are split, and a file's candidates always stay in the same set. Sets are named after their area: `php-app-http-1`, `ts-src-lib`.

## What gets removed

The engine gives every candidate a **removal**:

| Removal | What's deleted |
|---|---|
| `file` | the whole file |
| `declaration` | the declaration's span, plus its docblock, comments and decorators above it, and a trailing `;` or `,` |
| `export_keyword` | just the `export` keyword, when an export is used in its own file but nowhere else |
| `none: <why>` | nothing: the candidate is skipped, with the reason |

Candidates are skipped when removing them alone isn't safe, for example a variable declared in the same statement as others, a promoted constructor property, or a Python method whose removal would leave an empty class body.

After the removals, **imports the removal left unused** are removed too. Only imports that were used before and aren't now: Scupper compares the unused imports before and after the edit.

Blank lines are tidied: blank lines on both sides of a removal merge into one gap, and no blank lines are left before a closing brace or at the end of a file.

## Deletion-only, proved

Every edited file is checked to be a **subsequence** of the original: the new text can be obtained by deleting characters from the old one. If any edit would add or change text, the set fails before anything else runs. No regexes, no rewriting, no model.

## Re-check

The engine runs again on the edited clone. The set fails if any file has new parse errors, or if the engine still reports something that was removed.

## Private clones

Each run clones the repository (`git clone --shared`) into `~/.scupper/fixes/<run>/base`, and each set gets its own clone under `sets/`. `node_modules` and `vendor/` are linked in from your checkout for the engine; verification installs fresh copies. Your repository is never written to. Patches are in `patches/<set>.patch`.

## When a set fails

With `--fixer`, a set that fails verification first goes to the **CI fixer**, an agent (Claude) that reads the failure and can only make the change smaller or remove more:

- **restore** one removed item (for example the constant a lint rule now misses);
- **delete whole lines that mention removed code** (a test of a removed function, a stale reference). Lines that don't mention a removed item can't be deleted, and the fixer is told never to delete a test just because it fails.

It can read files and search, but it has no way to write or rewrite code. Its result is checked like any edit (deletion-only against the original, the engine re-check) and verified again; if anything fails, it's discarded. Spend is capped per set (`--fixer-budget`, default $0.50) and per run (`--fixer-max`, default $5), and each fixer run is journaled with what it did and spent.

If the fixer can't save it, the set is split in half and each half is tried again, down to two levels. One bad candidate doesn't block the rest.
