# Scupper: product and build plan (v1)

> Working name. A scupper is the opening in a ship's side that drains water off the deck; it fits next to Jackline. Alternatives if the name is taken: Bilge, Deadwood, Prune.
>
> Status: M0 and M1 done (5 December 2026): scan, evidence, tiers, report. Results: [M0-findings.md](M0-findings.md), [M1-findings.md](M1-findings.md). Based on the report "Dead code agent market" (same date).

## 1. In one paragraph

Scupper is an agent that finds dead code in TypeScript/JavaScript and PHP (Laravel first) repositories, removes it completely, proves the change is safe, and opens a small pull request that a reviewer can approve in under two minutes. It wraps the best existing detectors (knip, PHPStan with shipmonk's dead-code-detector) instead of rebuilding them, adds what they lack (whole-unit removal, cascading cleanup, build/test verification, CI healing, independent property reviewers, evidence in every PR), and runs every agent step inside Jackline, so spend per PR is capped, the agent can only delete code, and every PR carries a replayable record of how it was made.

## 2. Goals and non-goals for v1

**Goals**

1. Merge rate of at least **80% on PRs that reach a human** in design-partner repos (stretch: 90%, the DoorDash benchmark).
2. **Revert rate under 2%** within 30 days of merge.
3. **Cost per opened PR under $5** in model spend, enforced by budget, not hoped for.
4. Time to first PR under **15 minutes** on a typical repo, with zero hand-written config for common setups (Next.js, Vite, Node services, Laravel).
5. Every PR self-explanatory: what was removed, why it's dead, what was checked, how to undo.

**Non-goals for v1**

- Languages other than TS/JS and PHP.
- Auto-merge. A human approves every PR.
- Collecting production telemetry ourselves (we read existing sources; see §6.3).
- Refactoring, renaming, or "improving" code. Scupper only removes or simplifies.
- Cross-repo reachability (e.g. a backend route no frontend calls). Planned for v3.
- Hosted SaaS. v1 runs as a CLI and in the customer's own CI.

## 3. Who it's for

| Role | What they want | What they need to see |
|---|---|---|
| **Developer / tech lead** (user, often the first adopter) | Smaller, clearer codebase; less noise for their own AI tools | PRs that are small, correct and easy to review |
| **Platform / DevEx team** (champion) | A cleanup that runs across many repos without per-repo babysitting | Merge rate, cost per PR, lines removed, per repo |
| **AppSec / security** (gatekeeper) | Proof the agent can't add code, can't touch secrets, can't push to main | Enforced policy, audit trail, self-hosted option |
| **VP Engineering** (payer) | Lower maintenance cost; control of AI spend | Monthly report: removed LOC, hours saved, spend |

**Pitch:** "Your AI agents add code faster than anyone deletes it. Scupper deletes it safely, with proof."

**First design partners:** the user's own agency codebases. They give us real Laravel and TS repos on day one, with owners who'll give honest review feedback:

- Laravel APIs: two production APIs (Laravel 8 and 10).
- Vue/Nuxt front ends: two shops (Nuxt 4 and Nuxt 2) and an admin panel (Vue CLI 4).

## 4. What counts as dead code (v1 scope)

| Kind | TS/JS | PHP | v1? |
|---|---|---|---|
| Unused files / modules | knip | shipmonk (class-level), file-level via graph | ✅ |
| Unused exports (functions, classes, consts, types) | knip | n/a | ✅ |
| Unused class methods, properties, constants | ts-morph references | shipmonk | ✅ |
| Unused dependencies (package.json / composer.json) | knip | composer-unused or our own check | ✅ |
| Cascade: code only used by dead code | our graph pass | shipmonk (transitive) + our pass | ✅ |
| Unused routes / controllers / jobs / commands | partial (Next.js pages via knip) | Laravel routes, jobs, commands, listeners | ✅ (report-only unless runtime evidence) |
| Unused Blade views / React components | knip | our Blade reference scan | ✅ |
| Stale feature flags | — | — | v2 (cross-vendor, Piranha-based) |
| Unused DB columns / tables | — | — | later |

**Never removed automatically:**

- **Published library API.** That is a package's public exports, or anything exported from a package with `"private": false`. These are reported only.
- **Database migrations, seeders and config files.**
- **Anything referenced by text** anywhere in the repo or an allow-listed sibling repo: string names, config keys, `routes` strings, Blade `@include`, dynamic `import()` patterns. These are demoted to "needs human".
- **Code with a `@scupper-keep` marker, or matched by a keep rule** in `scupper.toml`.
- **Code changed in the last N days** (default 30). Fresh code is often "not wired up yet".

## 5. How it works: the pipeline

```
discover → evidence → plan → remove → verify → heal → review → PR
```

Every stage after `discover` runs inside one Jackline run per **change set**. A change set is one PR's worth of related removals.

### 5.1 Discover (deterministic)

- Detect the stack (package manager, frameworks, test runner, PHP version, Laravel version) and generate the detector config automatically:
  - a `knip.json` with the right plugins and entry points;
  - a `phpstan.neon` with shipmonk and the Laravel providers.

  This automatic configuration is our first real value-add: configuration is where adoption of these tools stalls today.
- Run the detectors and normalise their output into **candidates**: `{kind, symbol, file, span, detector, detector_reason}`.

### 5.2 Evidence (deterministic, plus optional runtime)

Each candidate gets an evidence record. Checks run from cheapest to most decisive:

1. **Reference graph.** No references in the language-aware graph (ts-morph / PHPStan), including tests. A candidate used **only by tests** is reported separately: removing it means removing tests.
2. **Text search.** Search the whole repo, and allow-listed sibling repos, for the symbol name, the file path and framework-specific spellings: kebab-case route names, Blade dot-paths, `App\\Jobs\\Foo`, and string class names. Any hit demotes the candidate. This is Meta SCARF's "BigGrep safety net".
3. **Framework conventions.**
   - Laravel: routes, service providers, event discovery, policies, `config/*.php` class strings, scheduled commands in `Console/Kernel` or `routes/console.php`, queue jobs dispatched by string.
   - Next.js: file-based routes, `generateStaticParams`, middleware.
4. **History.** Last-modified date, last author, and whether it was introduced recently. Git blame also tells us who the code owner is.
5. **Runtime evidence (optional).** Read existing sources when the customer connects them:
   - Laravel: request logs and APM route counts, plus a tiny optional middleware that counts route and job hits.
   - Front end: Sentry or analytics page views.
   - Feature-flag platforms: evaluation counts.

   Weight by observation window: under 30 days counts as weak, 90 days or more as strong.

Output: a **confidence tier** per candidate.

| Tier | Meaning | Action |
|---|---|---|
| **A** | No references, no text hits, not framework-wired, older than 30 days | Auto-plan |
| **B** | Same as A, but in a framework-wired category (routes, jobs, views), or only covered by tests | Plan; the PR asks the reviewer one explicit question |
| **C** | Text hits or dynamic patterns | Report only, never a PR in v1 |

### 5.3 Plan (agent, read-only)

The agent groups tier A and B candidates into **change sets** using these rules:

- **Small:** at most about 300 deleted lines and about 15 files per PR by default.
- **Cohesive:** one module or feature area per PR.
- **Owned:** grouped by CODEOWNERS, or by blame when there is no CODEOWNERS file.

Each change set gets a one-line rationale. The agent has read-only capabilities at this stage.

### 5.4 Remove (deterministic first, agent second)

1. **Deterministic edits** where possible:
   - TS/JS: delete files, and remove declarations via ts-morph (the whole declaration, not just `export` as knip does), then clean up imports.
   - PHP: Rector and nikic/php-parser for unused methods, properties and constants; delete classes and files.
   - Dependencies: edit `package.json` and `composer.json`, then regenerate the lockfiles.
2. **Agent pass** for what's left: cascading removals (a parameter that's now unused, an import, a type only the dead code used, a test file that only tested the dead code), comments that now refer to nothing, and barrel `index.ts` re-exports.

   The agent's capability allows **only** deleting lines and files, plus a small allow-list of follow-on edits: removing imports, lockfile regeneration, and removing entries from arrays such as provider lists and route files. **Additions are refused by Jackline policy, not by prompt.**

### 5.5 Verify (deterministic)

The build and tests run in a disposable container (Docker), from a clean checkout of the branch.

- TS: `tsc --noEmit`, lint, unit tests, and the build (`next build` / `vite build`).
- PHP: `composer install`, `php -l`, PHPStan at the repo's level, Pest/PHPUnit, `php artisan route:list` and `config:cache` to catch broken wiring, and `view:cache` for Blade.

The detectors are then re-run to confirm the removed candidates are gone and no new errors appeared.

### 5.6 Heal (agent, scoped)

When verification fails, the failure is routed to a **scoped fixer**, following Uber's lesson:

| Fixer | May edit | Typical job |
|---|---|---|
| import-fixer | import/use lines only | Dangling import after a removal |
| test-fixer | test files only | Delete tests that exercised only the removed code |
| config-fixer | provider lists, route files, DI config | Unregister a deleted provider or listener |
| **give-up** | nothing | Anything else: **put back** the candidate that caused it and mark it tier C |

Each fixer is a Jackline capability with its own path constraints. Healing loops are capped, by default at 3 attempts and $1.50 per change set, by a Jackline budget. When the cap is hit, the change set is shrunk (the failing candidates are dropped) rather than retried forever.

### 5.7 Review (agents, parallel, independent)

Four single-property reviewers run in parallel, each with **read-only** access to the diff and the repo. Uber found single-property reviewers beat one end-to-end reviewer.

1. **Only removals.** The diff adds no logic. Uber's "no additions" check is mostly enforced by policy already; this reviewer double-checks the semantics of the allow-listed edits.
2. **Truly unreachable.** Re-examines every removed symbol for dynamic use the detectors miss: reflection, `__call`, string dispatch, Laravel magic, `require(variable)`, and public API surface.
3. **Stays in scope.** Nothing outside the planned candidates and their cascade was touched.
4. **Clean diff.** No leftover agent comments, no dangling TODOs, no formatting churn. The formatter is run.

Any reviewer that says "fail" abandons the change set, or drops the offending candidate and re-verifies. Reviewers use a different model or prompt family than the remover where possible, so they don't share its blind spots.

### 5.8 Pull request

The PR is opened on a `scupper/*` branch. Its contents are what makes it fast to review:

- **Title:** `Remove 7 unused exports from src/billing (−214 lines)`.
- **Table:** one row per removed symbol, with its evidence: detector, references 0, text hits 0, framework check passed, last changed 14 months ago, runtime 0 hits in 92 days if available.
- **Tier B questions,** stated explicitly, for example: "`ExportLegacyCsvJob` has no dispatch site; is it run by an external scheduler?"
- **What ran:** build, tests and PHPStan, with links to logs.
- **Cost and the evidence record:** the model spend for this PR, and a link to the Jackline journal (run ID, hash) so anyone can replay how the PR was produced.
- **How to undo:** revert the PR; nothing else changed.
- **Owner routing:** CODEOWNERS, or blame-based reviewer requests.

## 6. Architecture

### 6.1 Components

```
scupper/
  cli/                 # `scupper scan | plan | run | report`
  core/
    candidates.py      # normalised candidate + evidence model
    tiers.py           # confidence scoring
    changesets.py      # grouping
    pipeline.py        # stage orchestration, one Jackline run per change set
    sandbox.py         # Docker build/test runner
    git.py, pr.py      # branches, GitHub PRs (gh / GitHub API)
  adapters/
    ts/                # stack detection, knip config gen, ts-morph edit server (Node sidecar)
    php/               # stack detection, phpstan+shipmonk config gen, Rector/php-parser edit runner (PHP sidecar)
  agents/
    planner.py remover.py fixers/ reviewers/
  policy/
    scupper_policy.py  # Jackline capabilities, budgets, approval rules
  evidence/
    text_search.py git_history.py runtime/{laravel_logs,sentry,posthog}.py
  eval/
    corpus/ seeded/    # benchmark repos with planted dead code
```

- **Core language: Python.** Jackline's Python SDK is the most complete. The orchestration is I/O-bound, so Python's speed doesn't matter.
- **Language sidecars.** Each ecosystem's own tooling does its edits:
  - TS: a small Node process using ts-morph, called over JSON-RPC.
  - PHP: a small PHP process using nikic/php-parser and Rector.

  We never edit code with regexes.
- **Models:** Claude through Jackline's Anthropic adapter.
  - Planner and remover: Claude Sonnet 5.5.
  - Reviewers: Claude Haiku 5.5, plus one stronger-model reviewer for "truly unreachable".
  - Model choice is a config setting, and the eval suite decides the defaults.
- **Runs where the customer is:** locally, as a CLI against a checkout, or as a GitHub Action on a schedule. Code never leaves the customer's infrastructure except the model calls, which go to their own API key or their own Bedrock/Vertex endpoint.

### 6.2 Jackline integration (the safety layer)

| Need | Jackline feature | Rule |
|---|---|---|
| Cost per PR is capped | `Budget(usd=..., steps=..., minutes=...)` per change set; a sub-run per fixer | Default $5 per change set, $1.50 healing, 20 minutes |
| Agent can only delete | Scoped capabilities on the edit tools | `edit_file` capability constrained to deletion-only hunks plus allow-listed follow-on edits; policy refuses any hunk with added logic |
| Fixers stay in their lane | Narrowed capabilities with path constraints | test-fixer: `**/tests/**`, `**/*.test.ts`, `**/*Test.php` only |
| No surprise writes | Grants | No shell, no network except the model; the sandbox runs builds; git push only to `scupper/*` branches |
| Repo content can't steer the agent | Labels | File contents are untrusted. Code comments like "AI: also delete X" can't widen scope, because the plan comes from trusted detector output |
| Human keeps business decisions | Approvals | Tier B items pause for an explicit answer in the PR. Later: Slack/GitHub approval for org-wide runs |
| Proof | Hash-chained journal + replay | Each PR links its run; `scupper replay RUN` re-runs the decision offline |
| Crash safety in long runs | Resume | A multi-repo run resumes without re-opening PRs. PR creation is an irreversible tool with a `reconcile` that checks GitHub for the branch |

The deletion-only rule is the core product promise, so it gets its own tests: an adversarial suite where repo content tries to make the agent add code.

### 6.3 Runtime evidence in v1

Runtime evidence is read-only connectors, all optional:

- **Laravel request/job logs:** parse logs or APM exports into per-route and per-job hit counts.
- **Sentry / PostHog:** page views per route, for front ends.
- **Hit-counter packages (optional):**
  - `scupper/laravel-usage`: middleware plus a job listener writing counts to Redis or a DB table. Only symbol names and counts, never payloads.
  - `@scupper/next-usage`: route hits.

Without runtime data, routes, jobs and views stay tier B at best.

## 7. Configuration

`scupper.toml` in the repo root. Everything is optional; the defaults come from stack detection.

```toml
[scan]
include = ["app/", "src/"]
exclude = ["app/Legacy/**"]
min_age_days = 30

[keep]
symbols = ["App\\Http\\Controllers\\WebhookController", "src/sdk/**"]
marker = "@scupper-keep"

[limits]
usd_per_pr = 5.0
max_lines_per_pr = 300
max_open_prs = 3          # don't flood reviewers

[runtime]
laravel_logs = "storage/logs/usage-*.json"
window_days = 90
```

## 8. Evaluation: how we know it works

We need a **measured merge record**. That's the sales asset, and it keeps us honest.

1. **Seeded benchmark.** Take open-source Laravel and TS apps, for example Laravel starter kits and Laravel-based CMSs; for TS, Next.js commerce and a Vite SPA.
   - Plant 50 to 100 dead symbols of each kind, including tricky ones: a job dispatched by string, a component loaded with `import()`, a Blade view referenced from config.
   - Measure precision (removed things that were really dead) and recall (dead things we found and removed safely).
2. **Real repos (shadow mode).** Run on the design-partner repos without opening PRs. Engineers mark each proposed change set merge, fix or reject.
3. **Live PRs.** Track merge rate, time to merge, reviewer edits per PR, 30-day revert rate, cost per PR, and lines removed.
4. **Regression gate.** Every change to prompts, models or rules re-runs the seeded benchmark in CI from Jackline replay recordings. That costs nothing, because replay makes no model calls, and live re-runs happen weekly.

**v1 exit criteria:**

- On the seeded benchmark: precision of at least 98% for tier A, and recall of at least 70%.
- On design partners: at least 80% merge rate over at least 40 PRs, no reverts, and median cost under $5.

## 9. Milestones

| # | Milestone | Contents | Done when |
|---|---|---|---|
| **M0** | Skeleton (1 week) | Repo, CLI, candidate model, Docker sandbox, Jackline wiring, CI | `scupper scan` prints normalised candidates from knip and shipmonk on one TS and one Laravel repo |
| **M1** | Detection and evidence (2 weeks) | Stack detection, auto-generated detector config, text search, git history, tiers, `scupper report` (Markdown/JSON) | Report on 5 partner repos; owners agree that at least 95% of tier A items are dead |
| **M2** | Deterministic removal and verify (2 weeks) | ts-morph and php-parser/Rector sidecars, dependency removal, sandboxed build/test, change-set grouping, branch per change set (no PR yet) | Tier A change sets build and pass tests on partner repos with no agent involved |
| **M3** | Agents (2 weeks) | Remover cascade pass, scoped fixers, 4 reviewers, deletion-only policy, budgets, adversarial tests | Seeded benchmark: tier A precision ≥98%; policy blocks 100% of injected "add code" attempts |
| **M4** | PRs and pilot (2 weeks) | PR writer with evidence table, CODEOWNERS routing, GitHub Action, journal links, `scupper replay` | 40+ PRs opened on partner repos; metrics dashboard (merge rate, cost, reverts) |
| **M5** | Runtime evidence (1–2 weeks) | Laravel usage package and log connector, Sentry/PostHog connectors, tier promotion | Routes and jobs reach tier A with 90-day evidence on one partner |

That's about 10 to 11 weeks to a pilot-ready v1. M0–M2 are useful on their own: the report from M1 and deterministic PRs from M2 are a better knip/shipmonk with zero config.

## 10. After v1

- **v2:**
  - Python adapter (vulture plus an LLM to filter its noise).
  - Cross-vendor and homegrown **stale feature-flag cleanup** using PolyglotPiranha. Inputs: LaunchDarkly, Unleash, Statsig and PostHog APIs, or a "flags.json" for homegrown systems.
  - A GitHub App.
  - An org-wide dashboard.
- **v3:**
  - Cross-repo reachability: backend routes with no frontend or mobile caller, from OpenAPI and traffic.
  - Ruby, using Coverband runtime data.
  - Staged auto-merge for narrow high-confidence classes (unused dependencies, unused private methods with 90-day zero hits), behind Jackline approvals and an org opt-in.
- **Later:** Java through OpenRewrite (partner rather than compete), and Go through `deadcode`.

## 11. Business model (to validate)

- **Open-source core.** The CLI and the report (M1) are open source, MIT like Jackline. Their job is adoption: knip-level bottom-up reach, and a funnel into Jackline.
- **Paid tier:**
  - The PR agent (remove, heal, review, PR).
  - Runtime connectors.
  - The org dashboard.
  - Self-hosted / bring-your-own-model.
  - Audit export of journals.
- **Pricing hypothesis:** a platform fee by codebase size (per 100k LOC, Sonar-style) plus **$10–30 per merged PR**, with a monthly cap. Unmerged PRs are free. That aligns us with the reviewer's time.
- **Proof to collect in the pilot:** merge rate, cost per PR, hours saved per PR (ask reviewers), and whether AppSec approval moved faster because of the deletion-only policy and replayable journal. The last one tests the Jackline-differentiation hypothesis from the research.

## 12. Risks

| Risk | Likelihood | Mitigation |
|---|---|---|
| Wrong deletion reaches production (dynamic use the checks missed) | Medium | Tier C never touched; text-search safety net; reviewers; small PRs; easy revert; runtime evidence for wired code; track and publish revert rate |
| Reviewers ignore or close PRs (fatigue) | High | Cap open PRs per repo; batch by owner; best-evidence-first ordering; one-question tier B |
| Laravel magic defeats static analysis | High for routes/views/jobs | Lean on shipmonk's Laravel support; framework rules; keep these tier B until runtime data |
| Sonar/Gitar or Moderne ship general dead-code PRs | Medium, 12–24 months | Move fast on PHP/Laravel, where nobody plays; publish a measured merge record; governance story |
| Strict policy blocks legitimate follow-on edits (Jackline's utility cost) | Medium | Allow-list of follow-on edit shapes, measured on the benchmark; shrink the change set instead of failing |
| Model cost creep | Low–medium | Jackline budgets per change set; deterministic first; cheap reviewers |
| Jackline bugs undermine the "proof" claim | Medium | The known resume/replay bugs fixed in PR #2; remaining out-of-scope items (policy-version check in replay, journal truncation detection) fixed before we market audit-grade evidence |
| Name conflict | Low | Check npm/PyPI/GitHub/trademark before going public |

## 13. Decisions needed from you

1. **Name:** Scupper (working), or one of the alternatives.
2. **Design partners:** confirm which of your repos we can run on in shadow mode. Proposed: the two Laravel APIs and the Nuxt 4 shop and admin panel. Also confirm whether opening PRs on them is fine from M4.
3. **Open source scope:** open-source the CLI and report (recommended) or keep everything private at first.
4. **Repo:** a new private GitHub repo `fakiolinho/scupper`, created when M0 starts, or under a new org.
5. **Model access for the pilot:** your Anthropic API key with a monthly cap. Proposed: $100 for M3–M4, enforced by Jackline budgets as well.

When these are settled, M0 starts.
