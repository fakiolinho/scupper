# Reporting a false positive

A **false positive** is live code that Scupper marked **safe to remove** (tier A). That's the most important kind of bug, because tier A is what gets removed.

## First, keep it

Add `@scupper-keep` above it, or a pattern in `scupper.toml` (see [Keeping code](keeping-code.md)), so your work isn't blocked.

## Then tell us

Open a [false positive issue](https://github.com/fakiolinho/scupper/issues/new?template=false_positive.yml) with:

- **How the code is reached.** A route, a config entry, a framework convention, a string built at runtime, another repository?
- **A minimal reproduction:** the smallest files that show it. A few files in a directory are enough; you don't need to share your project.
- **The candidate** from `scupper scan --json` (its `kind`, `symbol`, `reason` and `evidence`).

Every false positive so far became a general rule with a test fixture, not a special case.
