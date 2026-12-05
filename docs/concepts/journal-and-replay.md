# Journal and replay

Every scan and fix is a [Jackline](https://github.com/fakiolinho/jackline) run.

- **Granted tools.** A run may use only the steps it declares. A scan can `read_config`, run `scupper_engine` and `gather_evidence`, and nothing else. A fix adds `apply_change_set`, `engine_recheck`, `verify_checkout`, `run_fixer`, `create_branch` and `open_pull_request`.
- **Effect classes.** Each step declares what it does to the world: read-only, idempotent, or irreversible. Pushing a branch and opening a pull request are the only irreversible steps.
- **Budgets.** A scan has 45 minutes and 10 steps; a fix has 6 hours and 400 steps. A run can't exceed them.
- **Journal.** Each step is written down before it runs and after it completes, with its arguments and result, in a hash-chained journal at `~/.scupper/journal.db`.

## Replay

```bash
scupper replay scan-20261205-172045-fb9015
```

Replay runs the same code, but every step returns its recorded result instead of running. Nothing is parsed, searched or executed, so a replay takes milliseconds and shows exactly what the original scan saw, even after the code has changed. If the replayed steps diverge from the recording, replay fails.

`scupper report --run <id>` uses the same mechanism to write a report from a recorded scan.

## Run ids

Run ids look like `scan-20261205-172045-fb9015`: the kind, the UTC date and time, and a random suffix. Every `scupper scan` and `scupper fix` prints its id.
