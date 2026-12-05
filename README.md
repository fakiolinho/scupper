# Scupper

Scupper finds dead code and removes it with proof. It opens small, verified pull requests that a reviewer can approve in under two minutes.

It wraps the best existing detectors, [knip](https://knip.dev) for TypeScript/JavaScript and [PHPStan](https://phpstan.org) with [shipmonk's dead-code-detector](https://github.com/shipmonk-rnd/dead-code-detector) for PHP. On top of what they find, it adds what they leave out:

- complete removal, including code that only the dead code used;
- build and test verification in a sandbox;
- scoped CI fixers;
- independent reviewers;
- an evidence table in every PR.

Every step runs inside [Jackline](https://github.com/fakiolinho/jackline), which enforces three things: model spend per PR is capped, the agent can only delete code, and every PR links a replayable record of how it was made.

> **Status: M0 (scan only).** Scupper finds and lists candidates. Nothing is removed yet. See [docs/PLAN.md](docs/PLAN.md) for the roadmap.

## Quick start

```bash
uv tool install git+https://github.com/fakiolinho/scupper   # or: uv sync && .venv/bin/scupper
scupper doctor
scupper scan path/to/repo
```

```text
Scanned /work/shop-api
  stack: PHP (laravel 10)
  run:   scan-20261205-142233-1a2b3c  (6.1s; replay with `scupper replay scan-20261205-142233-1a2b3c`)

348 candidates
  method            294
  property           36
  enum_member        18
```

Useful options:

- `--json`: every candidate, with its detector's reason.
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

A candidate is what a detector reports, **not** proof that the code is safe to delete. From M1 on, Scupper checks each one further (text references, framework wiring, git history, optional production usage) and gives it a confidence tier.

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
