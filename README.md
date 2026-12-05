# Scupper

Scupper finds dead code and removes it with proof. It opens small, verified pull requests that a reviewer can approve in under two minutes.

Scupper is free and open source. Today it finds candidates with [knip](https://knip.dev) (TypeScript/JavaScript) and [PHPStan](https://phpstan.org) with [shipmonk's dead-code-detector](https://github.com/shipmonk-rnd/dead-code-detector) (PHP). Its own analysis engine will replace them, so Scupper won't depend on other tools' analysis: see [docs/ENGINE.md](docs/ENGINE.md). On top of finding dead code, it does what detectors don't:

- complete removal, including code that only the dead code used;
- build and test verification in a sandbox;
- scoped CI fixers;
- independent reviewers;
- an evidence table in every PR.

Every step runs inside [Jackline](https://github.com/fakiolinho/jackline), which enforces three things: model spend per PR is capped, the agent can only delete code, and every PR links a replayable record of how it was made.

> **Status: M1 (scan and report).** Scupper finds candidates, checks the evidence and gives each one a confidence tier. Nothing is removed yet. See [docs/PLAN.md](docs/PLAN.md) for the roadmap and [docs/M1-findings.md](docs/M1-findings.md) for results on real repositories.

## Quick start

```bash
uv tool install git+https://github.com/fakiolinho/scupper   # or: uv sync && .venv/bin/scupper
scupper doctor
scupper scan path/to/repo
```

```text
Scanned /work/shop-api
  stack: PHP (laravel 10)
  run:   scan-20261205-172045-fb9015  (24.0s; replay with `scupper replay scan-20261205-172045-fb9015`)

310 candidates
                      A     B     C
  method              0     2   260
  property            6     0    29
  enum_member         0     9     4
  all                 6    11   293
  A = no references found, B = one question first, C = keep
```

```bash
scupper report path/to/repo --out dead-code.md     # Markdown report for review
scupper report --run scan-20261205-172045-fb9015   # report on a recorded scan, without rescanning
```

Useful options:

- `--json`: every candidate, with its tier, the reasons and all the evidence.
- `--tier A`: show one tier only.
- `--kind method`: show one kind only.
- `--limit 0`: show counts only.

`scupper replay RUN_ID` shows a recorded scan again without running any detector.

## What it needs

- **For TypeScript/JavaScript:** Node, using the version in the repo's `.nvmrc` or `engines`. Scupper picks it from nvm if your PATH has a different one. The project's `node_modules` must be installed.
- **For PHP:** `php` and `composer`. The project's `vendor/` must be installed.

Scupper installs its own pinned PHPStan and shipmonk into `~/.scupper/cache`, never into your project.

Scupper never writes to the repository it scans. Its journal and cache live in `~/.scupper` (set `SCUPPER_HOME` to move them).

## Candidate kinds

| Kind | TS/JS (knip) | PHP (shipmonk) |
|---|---|---|
| `file` | unused files | — |
| `export`, `type` | unused exports and types | — |
| `method`, `property`, `constant` | — | unused class members |
| `enum_member` | unused enum members | unused enum cases |
| `class_member` | unused class members | other dead members |
| `dependency`, `dev_dependency` | unused packages | — |

A candidate is what a detector reports, **not** proof that the code is safe to delete.

## Tiers

Scupper checks the evidence for each candidate and gives it a tier:

| Tier | Meaning | What happens later (M2+) |
|---|---|---|
| **A** | No references of any kind, not framework-wired, older than 30 days | Planned for removal automatically |
| **B** | Probably dead, but one question first (the reason says which) | The PR asks the reviewer that question |
| **C** | Keep: something references it, or it isn't the kind of code we remove | Never touched |

The checks:

- **Text references:** the name searched across the repository's other files, the way code would name it. This is the "grep safety net" from Meta's SCARF. Docs, lockfiles and the candidate's own file don't count.
- **Laravel:**
  - routes in every style, including `'Controller@method'` under a group namespace;
  - naming conventions (`boot*`, `scope*`, accessors, `$redirectTo`, `$casts`, ...);
  - relationships;
  - public properties used as Blade variables.
- **Installed packages:** a member that something in `vendor/` uses by name, such as a framework hook or a package option.
- **Tooling:** test files, tool configs and packages that tools load by name.
- **Git history:** code changed in the last 30 days, or with uncommitted changes, is never tier A.
- **Detector health:** if a detector couldn't load the project's config, nothing from that run goes above tier B.

## Configuration (optional)

`scupper.toml` in the repository root:

```toml
[scan]
min_age_days = 30                 # code changed more recently is never tier A

[keep]
symbols = ["App\\Legacy\\*", "src/sdk/**"]   # globs on the symbol or the file: always tier C
marker = "@scupper-keep"          # a comment right above a declaration keeps it
```

## Development

```bash
uv sync
uv run pytest                      # unit tests
uv run pytest -m integration       # runs real knip and PHPStan on fixtures (needs node, php, composer)
uv run pytest -m docker            # sandbox tests (needs Docker)
uv run ruff check && uv run ruff format --check
```

## License

MIT
