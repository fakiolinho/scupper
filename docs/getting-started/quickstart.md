# Quickstart

## 1. Scan

```bash
scupper scan path/to/repo
scupper scan https://github.com/acme/shop-api   # or a git URL: Scupper clones it under ~/.scupper/remotes
```

Scupper analyses the repository, checks the evidence for every candidate and prints counts by kind and tier, then the first 25 candidates, tier A first.

```text
310 candidates
                      A     B     C
  method              0     2   260
  property            6     0    29
  enum_member         0     9     4
  all                 6    11   293
  A = no references found, B = one question first, C = keep
```

Narrow it down:

```bash
scupper scan . --tier A              # only tier A
scupper scan . --kind file --limit 0 # count unused files only
scupper scan . --json > scan.json    # everything, with evidence
```

## 2. Read the report

```bash
scupper report path/to/repo --out dead-code.md
```

The report is written for review: tier A grouped by file with why each is dead, tier B with the question to answer, and why tier C is kept. To report on a scan you already ran, without scanning again:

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
