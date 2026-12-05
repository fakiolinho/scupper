# Scupper

**Find dead code, and remove it with proof.** A scupper is the opening in a ship's side that lets water drain off the deck. Scupper does the same for a codebase: it finds code nothing uses, and takes it away in small changes a reviewer can approve in two minutes.

Scupper is free and open source (MIT). It's one Rust binary, with its own analysis engine for **TypeScript/JavaScript (Vue, Svelte), PHP (Laravel) and Python**.

<div class="grid cards" markdown>

-   :material-graph-outline: **Its own engine**

    ---

    tree-sitter for parsing, then Scupper's own indexing, module resolution, framework entry points and whole-graph reachability. Your project doesn't need anything installed.

    [:octicons-arrow-right-24: The engine](concepts/engine.md)

-   :material-scale-balance: **Evidence, not guesses**

    ---

    Every candidate is checked against text references, framework wiring, installed packages and git history, then given a tier: remove, ask, or keep.

    [:octicons-arrow-right-24: Evidence and tiers](concepts/evidence-and-tiers.md)

-   :material-content-cut: **Deletion-only removal**

    ---

    Removals are deterministic deletions of exact spans, checked to add or rewrite nothing, in private clones. Your repository is never written to.

    [:octicons-arrow-right-24: Removal](concepts/removal.md)

-   :material-check-decagram: **Verified**

    ---

    Each change set is installed, type-checked, built and tested in Docker against a baseline of the untouched code.

    [:octicons-arrow-right-24: Verification](concepts/verification.md)

</div>

## What it looks like

```bash
scupper scan .            # candidates, with a tier each
scupper report . --out dead-code.md
scupper fix .             # remove tier A, verified, as patches
```

```text
Scanned /work/shop-api
  stack: PHP (8,412 files, 312,950 lines); laravel
  run:   scan-20261205-172045-fb9015  (2.1s; replay with `scupper replay scan-20261205-172045-fb9015`)

37 candidates
                      A     B     C
  file               12     3     0
  method              6     9     2
  all                23    12     2
  A = no references found, B = one question first, C = keep
```

## Why another dead-code tool?

Detectors such as knip, vulture or PHPStan rules list candidates and stop. Turning a list into a merged change is the expensive part: someone has to check each one, delete it cleanly, fix what breaks and convince a reviewer. Scupper does that part, and keeps a record of how:

- **Precision first.** Anything with a plausible reference stays out of tier A. On five production repositories, every tier A candidate was checked by hand and was dead.
- **Small changes.** At most 15 files and 300 lines per change set, grouped by area.
- **A replayable record.** Every scan and fix is a [Jackline](https://github.com/fakiolinho/jackline) run: each step is a granted tool effect under a budget, journaled before and after it runs, and replayable offline.

!!! info "Status"
    Scupper is pre-1.0. `scan`, `report`, `replay` and `fix` (with `--pr` to open pull requests) work today; CI fixers and reviewer agents come next. See the [plan](PLAN.md).
