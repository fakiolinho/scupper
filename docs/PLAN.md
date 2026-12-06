# Scupper: plan (v1)

> Working name. A scupper is the opening in a ship's side that drains water off the deck; it fits next to Jackline. Alternatives if the name is taken: Bilge, Deadwood, Prune.
>
> Status (6 December 2026, release 0.4.1): M0, M1, M2, E1, E4 and E5 are done; from M3, the CI fixer (`fix --fixer`); from M4, the pull request writer and `fix --pr`. Scupper is one Rust binary on crates.io, scans repositories by path or URL, and verifies removals in Docker with MySQL or Postgres for test suites. Next: independent reviewer agents (M3), CODEOWNERS routing and a GitHub Action (M4), runtime evidence (M5), more languages. Results: [M0](M0-findings.md), [M1](M1-findings.md), [E1](E1-findings.md), [E4](E4-findings.md), [M2](M2-findings.md).
>
> **Direction, decided 5 December 2026:**
> - Scupper is a **free, open-source tool**, not a business. There is no pricing, no paid tier and no sales.
> - It does **not depend on other tools' analysis**: knip and PHPStan/shipmonk were replaced by Scupper's own engine ([ENGINE.md](ENGINE.md)) and have been removed.

## 1. In one paragraph

Scupper is an agent that finds dead code in TypeScript/JavaScript and PHP (Laravel first) repositories, removes it completely, proves the change is safe, and opens a small pull request that a reviewer can approve in under two minutes. It uses its own analysis engine to decide what's dead: tree-sitter for parsing, and our own indexing, resolution, framework rules and whole-graph reachability (see [ENGINE.md](ENGINE.md)). On top of that it does what no detector does: whole-unit removal, cascading cleanup, build/test verification, CI healing, independent property reviewers and evidence in every PR. It, and runs every agent step inside Jackline, so spend per PR is capped, the agent can only delete code, and every PR carries a replayable record of how it was made.

## 2. Goals and non-goals for v1

**Goals**

1. Merge rate of at least **80% on PRs that reach a human** in design-partner repos (stretch: 90%, the DoorDash benchmark).
2. **Revert rate under 2%** within 30 days of merge.
3. **Model spend under $5 per opened PR** for people running it with their own API key, enforced by a Jackline budget, not hoped for. Every stage that can be deterministic is.
4. Time to first PR under **15 minutes** on a typical repo, with zero hand-written config for common setups (Next.js, Vite, Node services, Laravel).
5. Every PR self-explanatory: what was removed, why it's dead, what was checked, how to undo.

**Non-goals for v1**

- Languages other than TS/JS and PHP.
- Auto-merge. A human approves every PR.
- Collecting production telemetry ourselves (we read existing sources; see §6.3).
- Refactoring, renaming, or "improving" code. Scupper only removes or simplifies.
- Cross-repo reachability (e.g. a backend route no frontend calls). Planned for v3.
- Hosted service. Scupper runs as a CLI and in your own CI, with your own model key.
- Making money. Scupper is free and open source (MIT).

## 3. Who it's for

Developers and teams who want a smaller, clearer codebase, with less noise for themselves and for their own AI tools. They need PRs that are small, correct and easy to review, with the evidence to trust them.

**First real codebases to test on:** the user's own agency codebases. They give us real Laravel and TS repos on day one, with owners who'll give honest review feedback:

- Laravel APIs: two production APIs (Laravel 8 and 10).
- Vue/Nuxt front ends: two shops (Nuxt 4 and Nuxt 2) and an admin panel (Vue CLI 4).

## 4. What counts as dead code (v1 scope)

| Kind | TS/JS | PHP | v1? |
|---|---|---|---|
| Unused files / modules | engine: module graph | engine: PSR-4 class graph | ✅ |
| Unused exports (functions, classes, consts, types) | engine | n/a | ✅ |
| Unused class methods, properties, constants | engine (name-based, then typed) | engine (name-based, then typed) | ✅ |
| Unused dependencies (package.json / composer.json) | engine | engine | ✅ |
| Cascade: code only used by dead code | engine: whole-graph reachability | engine: whole-graph reachability | ✅ |
| Unused routes / controllers / jobs / commands | engine: framework plugins | engine: Laravel plugin | ✅ (report-only unless runtime evidence) |
| Unused Blade views / Vue and React components | engine: template references | engine: Blade references | ✅ |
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
  - the entry points for the detected frameworks, from Scupper's own framework plugins;
  - nothing is generated for, or installed into, the project.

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
   - TS/JS: delete files, and remove whole declarations (with their docblocks) using the exact spans from Scupper's own index, then remove the imports that pointed at them.
   - PHP: the same span-based removal for unused methods, properties and constants; delete classes and files.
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
crates/
  scupper-engine/        # own analysis: tree-sitter parse, index, resolve, reachability (see ENGINE.md)
    src/lang/{ts,php,py}  # per-language indexers and resolvers, framework entry points
    src/imports.rs        # unused-import detection (for cleanup after removal)
  scupper/               # the CLI binary
    src/candidate.rs      # normalised candidate model
    src/evidence/         # text search, git history, Laravel routes, vendor references
    src/tiers.rs          # confidence scoring
    src/journal.rs        # Jackline runs: granted tools, budgets, journal, replay
    src/scan.rs report.rs
    src/fix/              # plan (change sets), edit (deletion-only), verify (Docker)
  later: agents (planner, fixers, reviewers), PRs, runtime evidence
```

- **Core language: Rust** (changed 5 December 2026; the plan first said Python). One binary with no runtime to install, the engine linked in, and Jackline's Rust kernel used directly.
- **Edits:** deterministic deletions of the engine's tree-sitter spans (whole files, declarations, `export` keywords, then orphaned imports), each checked to be deletion-only. We never edit code with regexes, and no ecosystem tooling is needed.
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
| Human keeps the judgement calls | Approvals | Tier B items pause for an explicit answer in the PR. Later: Slack/GitHub approval for org-wide runs |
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

We need a **measured merge record**. It keeps us honest, and it's what lets anyone else trust the tool.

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
| **E1–E5** | Own analysis engine (see [ENGINE.md](ENGINE.md)) | TS/JS module graph, framework plugins, PHP + Laravel, dependencies, light type inference | Every difference from knip/shipmonk on the benchmark is reviewed and explained; the adapters are removed |
| **M2** | Deterministic removal and verify (2 weeks) | Span-based removal from the engine's index, dependency removal, sandboxed build/test, change-set grouping, branch per change set (no PR yet) | Tier A change sets build and pass tests on the test repos with no agent involved |
| **M3** | Agents (2 weeks) | Remover cascade pass, scoped fixers, 4 reviewers, deletion-only policy, budgets, adversarial tests | Seeded benchmark: tier A precision ≥98%; policy blocks 100% of injected "add code" attempts |
| **M4** | PRs (2 weeks) | PR writer with evidence table, CODEOWNERS routing, GitHub Action, journal links | 40+ PRs opened on the test repos; merge rate, cost and reverts measured |
| **M5** | Runtime evidence (1–2 weeks) | Optional Laravel usage middleware and log reader, tier promotion | Routes and jobs reach tier A with 90-day evidence on one repo |

The engine milestones come first, because removal (M2) needs the engine's exact spans. Each milestone is useful on its own: a report from our own engine is already a zero-config detector.

## 10. After v1

- **v2:**
  - Python, in the engine (tree-sitter grammar plus our own indexer and framework plugins).
  - **Stale feature-flag cleanup** with our own boolean simplification: homegrown flags from a "flags.json", and flag-platform APIs where people want them.
  - A GitHub Action that runs it on a schedule.
- **v3:**
  - Cross-repo reachability: backend routes with no frontend or mobile caller, from OpenAPI and traffic.
  - Ruby, using Coverband runtime data.
  - Staged auto-merge for narrow high-confidence classes (unused dependencies, unused private methods with 90-day zero hits), behind Jackline approvals and an org opt-in.
- **Later:** Java, Go, Ruby and C as engine languages, as people ask for them.

## 11. Risks

| Risk | Likelihood | Mitigation |
|---|---|---|
| Wrong deletion reaches production (dynamic use the checks missed) | Medium | Tier C never touched; text-search safety net; reviewers; small PRs; easy revert; runtime evidence for wired code; track and publish revert rate |
| Reviewers ignore or close PRs (fatigue) | High | Cap open PRs per repo; batch by owner; best-evidence-first ordering; one-question tier B |
| Laravel magic defeats static analysis | High for routes/views/jobs | Our own Laravel plugin (routes, providers, conventions, Blade); keep these tier B until runtime data |
| Our engine finds less than knip/shipmonk at first | High during E1–E5 | Benchmark against them in development; every gap reviewed; precision before recall |
| Strict policy blocks legitimate follow-on edits (Jackline's utility cost) | Medium | Allow-list of follow-on edit shapes, measured on the benchmark; shrink the change set instead of failing |
| Model cost creep | Low–medium | Jackline budgets per change set; deterministic first; cheap reviewers |
| Jackline bugs undermine the "proof" claim | Medium | The known resume/replay bugs fixed in PR #2; remaining out-of-scope items (policy-version check in replay, journal truncation detection) fixed before we market audit-grade evidence |
| Name conflict | Low | Check npm/PyPI/GitHub/trademark before going public |

## 12. Decisions

Settled:
- **Purpose:** free and open source (MIT).
- **Analysis:** our own engine, with no third-party detectors at runtime. tree-sitter is used for parsing only.
- **Repo:** public at `fakiolinho/scupper`.
- **Language:** Rust for everything (engine and CLI).

Open:
1. **Name:** Scupper (working), or one of the alternatives. Check npm, PyPI and GitHub before publishing.
2. **Test repos:** the two Laravel APIs, the two Nuxt shops and the admin panel, in shadow mode. Opening PRs on them from M4 needs the owners' OK.
3. **Model key** for the agent milestones (M3–M4): your own, with a Jackline budget.
