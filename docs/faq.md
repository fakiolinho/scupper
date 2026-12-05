# FAQ

**Does Scupper change my repository?**
No. `scan` and `report` only read. `fix` works in clones under `~/.scupper/fixes/` and ends with patches and pull request descriptions. Only `fix --pr` (or `--branches`) pushes anything, to `scupper/<set>` branches.

**Do I need an API key?**
Only for the optional CI fixer (`scupper fix --fixer`), which calls the Claude API with your own key (`ANTHROPIC_API_KEY`) and is billed per token to your Claude Console account; a Claude subscription doesn't cover it. Everything else needs no key or account. See [Installation](getting-started/installation.md#do-i-need-an-api-key).

**Can I scan a repository without cloning it?**
Yes: give a git URL instead of a path, `scupper scan https://github.com/acme/shop-api`. Scupper keeps its own clone under `~/.scupper/remotes/` and updates it on every run.

**Does it use AI?**
Only if you ask. Analysis, evidence, removal and verification are all deterministic. `scupper fix --fixer` adds one agent, the CI fixer (Claude), for sets that fail verification: it can only restore removed items or delete lines that use removed code, its result is proved deletion-only and verified again, and its spend is capped. Independent reviewer agents come later.

**Does it send my code anywhere?**
No, unless you use `--fixer`: then the failing set's diff, the failure log and the files the fixer reads are sent to the Claude API. Everything else runs locally. Verification runs your project's install and test commands in Docker, which download packages the way your CI does.

**Why does nothing reach tier A?**
Usually missing git history (a shallow clone), so ages are unknown, or code changed in the last 30 days. Check the reasons in `scupper scan --tier B`.

**Why are unused dependencies never removed?**
A package can be needed at runtime by name, by a tool, or by a deploy script. Scupper reports them with the question; removing a dependency is your call.

**Which languages are next?**
Ruby, Java, C and Rust are planned, after typed member analysis for PHP and pull requests. See the [plan](PLAN.md).

**How does it compare with knip, vulture or PHPStan rules?**
They're detectors: they list candidates. Scupper is its own detector and then does the rest: evidence, tiers, deletion-only removal and verification. Earlier versions wrapped knip and shipmonk; Scupper's own engine replaced them. See [Engine design](ENGINE.md).
