# FAQ

**Does Scupper change my repository?**
No. `scan` and `report` only read. `fix` works in clones under `~/.scupper/fixes/` and ends with patches and pull request descriptions. Only `fix --pr` (or `--branches`) pushes anything, to `scupper/<set>` branches.

**Does it use AI?**
Not yet. Analysis, evidence, removal and verification are all deterministic. Agents come later, for fixing CI failures and independent review, under budgets.

**Does it send my code anywhere?**
No. Everything runs locally. Verification runs your project's install and test commands in Docker, which download packages the way your CI does.

**Why does nothing reach tier A?**
Usually missing git history (a shallow clone), so ages are unknown, or code changed in the last 30 days. Check the reasons in `scupper scan --tier B`.

**Why are unused dependencies never removed?**
A package can be needed at runtime by name, by a tool, or by a deploy script. Scupper reports them with the question; removing a dependency is your call.

**Which languages are next?**
Ruby, Java, C and Rust are planned, after typed member analysis for PHP and pull requests. See the [plan](PLAN.md).

**How does it compare with knip, vulture or PHPStan rules?**
They're detectors: they list candidates. Scupper is its own detector and then does the rest: evidence, tiers, deletion-only removal and verification. Earlier versions wrapped knip and shipmonk; Scupper's own engine replaced them. See [Engine design](ENGINE.md).
