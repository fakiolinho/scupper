# Scupper in CI

A scheduled job can scan the default branch and publish the report.

```yaml
# .github/workflows/dead-code.yml
name: Dead code
on:
  schedule:
    - cron: "0 6 * * 1"   # Mondays
  workflow_dispatch:

permissions:
  contents: read

jobs:
  scan:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0   # history gives candidates their age; without it nothing is tier A
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install --git https://github.com/fakiolinho/scupper scupper
      - run: scupper report . --out dead-code.md
      - run: cat dead-code.md >> "$GITHUB_STEP_SUMMARY"
```

!!! tip "Fetch the history"
    `fetch-depth: 0` matters: without history, every candidate's age is unknown and none reaches tier A.

To fail a build when new tier A dead code appears, use the JSON output:

```bash
scupper scan . --json | jq -e '.tiers.A == 0'
```
