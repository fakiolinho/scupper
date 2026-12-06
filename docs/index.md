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
scupper scan .                                  # what's unused, and what to do
scupper scan https://github.com/acme/shop-api   # or a repository by URL
scupper report . --style boxed                  # every item, for review
scupper fix .                                   # remove the safe ones, verified, as patches
```

```text
  ▄▀▀▀ ▄▀▀▀ █  █ █▀▀▄ █▀▀▄ █▀▀▀ █▀▀▄   v0.4.1
   ▀▀▄ █    █  █ █▀▀  █▀▀  █▀▀  █▀█    dead code, removed with proof
  ▀▀▀   ▀▀▀  ▀▀  ▀    ▀    ▀▀▀▀ ▀  ▀   https://fakiolinho.github.io/scupper/

✔ Analysed 3,674 files: 88 candidates (4.4s)
✔ Checking evidence (88 of 88) (1.8s)

  88 things look unused

    14  safe to remove   nothing refers to them, unchanged for a while
    43  check first      probably unused: one question each (below)
    31  keep             something still uses them: nothing to do

  Next
  1. scupper fix .
     removes the 14 safe item(s) in a private copy, checks the code still builds and passes
     its tests, and gives you patches to apply. Your repository isn't touched.
```

## Why another dead-code tool?

Detectors such as knip, vulture or PHPStan rules list candidates and stop. Turning a list into a merged change is the expensive part: someone has to check each one, delete it cleanly, fix what breaks and convince a reviewer. Scupper does that part, and keeps a record of how:

- **Precision first.** Anything with a plausible reference stays out of "safe to remove". On five production repositories, every item marked safe was checked by hand and was dead; verification still caught the one platform hook a test-only stub had hidden.
- **Small changes.** At most 15 files and 300 lines per change set, grouped by area.
- **A replayable record.** Every scan and fix is a [Jackline](https://github.com/fakiolinho/jackline) run: each step is a granted tool effect under a budget, journaled before and after it runs, and replayable offline.

!!! info "Status"
    Scupper is pre-1.0 (0.4). `scan`, `report`, `replay` and `fix` work today, on local repositories or by URL, with `--pr` to open pull requests and the optional CI fixer (`--fixer`). Independent reviewer agents and more languages (Ruby, Java, C, Rust) are next. See the [plan](PLAN.md) and the [changelog](https://github.com/fakiolinho/scupper/blob/main/CHANGELOG.md).
