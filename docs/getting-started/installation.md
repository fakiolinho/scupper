# Installation

Scupper is a single binary. You need **Rust 1.85 or newer** to build it.

=== "From GitHub"

    ```bash
    cargo install --git https://github.com/fakiolinho/scupper scupper
    ```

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
| **Docker** | Verifying removals in `scupper fix` | Use `scupper fix --no-verify` |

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
