# Installation

Scupper is a single binary.

=== "Prebuilt binary"

    Download the archive for your system from the [latest release](https://github.com/fakiolinho/scupper/releases/latest): macOS (Apple Silicon or Intel) or Linux (x86_64 or arm64). Check it against `SHA256SUMS`, unpack it, and put `scupper` on your `PATH`:

    ```bash
    tar -xzf scupper-v0.1.0-aarch64-apple-darwin.tar.gz
    sudo mv scupper-v0.1.0-aarch64-apple-darwin/scupper /usr/local/bin/
    ```

    On macOS, a binary downloaded with a browser may need `xattr -d com.apple.quarantine /usr/local/bin/scupper` before its first run.

=== "With cargo"

    Needs **Rust 1.90 or newer**.

    ```bash
    cargo install --locked scupper
    ```

    The latest unreleased code: `cargo install --locked --git https://github.com/fakiolinho/scupper scupper`.

=== "From a checkout"

    ```bash
    git clone https://github.com/fakiolinho/scupper && cd scupper
    cargo build --release
    ./target/release/scupper --version
    ```

## What else it uses

| Tool | Needed for | Without it |
|---|---|---|
| **git** | The age of each candidate; `scupper fix` clones | No candidate reaches tier A (age unknown) |
| **Docker** | Verifying removals in `scupper fix`; installing Composer packages for repositories given by URL | Use `scupper fix --no-verify` |
| **Claude API key** (`ANTHROPIC_API_KEY`) | Only the optional CI fixer, `scupper fix --fixer` | Nothing else needs it: failing change sets are split and retried instead |

## Do I need an API key?

No, unless you use `--fixer`. Scupper's analysis, evidence, tiers, removal, verification and pull requests are all deterministic and run on your machine.

The **CI fixer** is the one part that uses AI. When a change set fails verification, it sends the failure log and the set's diff to Claude, which can restore a removed item or delete lines that use removed code. Scupper is its own program, so it calls the Claude API directly:

- create a key in the [Claude Console](https://platform.claude.com) and `export ANTHROPIC_API_KEY=...` (or `ANTHROPIC_AUTH_TOKEN` for a bearer token) in the shell that runs `scupper fix --fixer`;
- a Claude.ai or Claude Code subscription doesn't cover it: the API bills per token, to the Console account;
- spend is capped: $0.50 per change set and $5 per run by default (`--fixer-budget`, `--fixer-max`).

## Repositories by URL

You don't need a local checkout. Any command takes a git URL:

```bash
scupper scan https://github.com/acme/shop-api
scupper fix git@github.com:acme/shop-api.git
```

Scupper clones it under `~/.scupper/remotes/<host>/<owner>/<repo>`, brings it up to date with the default branch on every run, and uses your git credentials for private repositories (an SSH key, or `gh auth setup-git` for HTTPS). For PHP projects it runs `composer install` in that clone, in Docker, so installed packages count as evidence.

Your project doesn't need its dependencies installed: no `node_modules`, `vendor/` or virtualenv. One thing helps on PHP: with `vendor/` present, members that installed packages call by name (framework hooks, package options) are recognised and kept.

Check everything with:

```bash
scupper doctor
```

```text
  ✔ scupper   0.1.0
  ✔ git       git version 2.47.0
  ✔ docker    running (27.3.1)
  journal   /home/you/.scupper/journal.db
```

## Where Scupper keeps its files

Everything lives in `~/.scupper`: the journal (`journal.db`) and the work directories of `scupper fix` (`fixes/<run>/`). Set `SCUPPER_HOME` to move it, or pass `--journal` to use another journal file.
