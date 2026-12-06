# Quickstart

## 1. Scan

```bash
scupper scan path/to/repo
scupper scan https://github.com/acme/shop-api   # or a git URL: Scupper clones it under ~/.scupper/remotes
```

Scupper analyses the repository, checks the evidence for every candidate, and tells you what to do:

```text
  88 things look unused

    14  safe to remove   nothing refers to them, unchanged for a while
    43  check first      probably unused: one question each (below)
    31  keep             something still uses them: nothing to do

  Next
  1. scupper fix .
     removes the 14 safe item(s) in a private copy, checks the code still builds and
     passes its tests, and gives you patches to apply. Your repository isn't touched.
  2. scupper report . --out dead-code.md
     a report to review the 43 to check: each has its question.
```

Then the counts by kind, and the items to act on: **Safe to remove** (with why each is unused) and **Check first** (with its question). Paths are clickable on most terminals; `--style boxed` draws the tables with borders.

What each group means for you:

- **Safe to remove:** run `scupper fix`. It removes them in a private copy and proves the code still works before giving you anything.
- **Check first:** answer the question for each (for example "changed 10 days ago: it may not be wired up yet"). If it's unused, delete it yourself, or wait until the question no longer applies and scan again; if it's needed, add `@scupper-keep` above it so it's never proposed again.
- **Keep:** nothing to do. Something still refers to them.

Narrow it down:

```bash
scupper scan . --tier A              # only "safe to remove" (B: check first, C: keep)
scupper scan . --kind file --limit 0 # count unused files only
scupper scan . --json > scan.json    # everything, with evidence
```

## 2. Read the report

```bash
scupper report path/to/repo --style boxed        # in the terminal
scupper report path/to/repo --out dead-code.md   # Markdown, to share
```

The report lists every item in its group (safe to remove, check first, keep) with where it is, when it last changed, and why it's unused, the question to answer, or why it's kept. In a terminal it's formatted, with long questions wrapped and clickable paths; written to a file or piped, it's Markdown. To report on a scan you already ran, without scanning again:

```bash
scupper report --run scan-20261205-172045-fb9015
```

## 3. Replay

Every scan is recorded. Replaying shows exactly what that scan saw, without running anything:

```bash
scupper replay scan-20261205-172045-fb9015
```

## 4. Remove

```bash
scupper fix path/to/repo
```

See [Your first fix](first-fix.md).
