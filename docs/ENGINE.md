# Scupper's analysis engine (design)

> Status: **E1, E4 and E5 done** (5 December 2026): TS/JS (Vue, Svelte), PHP (Laravel) and Python, in Rust under `crates/scupper-engine`. The third-party detectors (knip, PHPStan with shipmonk) and the comparison tooling have been removed, and the whole of Scupper is now Rust. Results: [E1-findings.md](E1-findings.md), [E4-findings.md](E4-findings.md) (unused npm, Composer and Python packages). E5 (typed PHP member accesses) found no extra dead code on the two Laravel APIs: most typed calls there go to framework classes, so they stay name-based (see the engine's Members section). E2 and E3 were folded into E1. The original proposal follows.
>
> Proposal, 5 December 2026. This replaces the third-party detectors (knip for TS/JS, PHPStan with shipmonk's dead-code-detector for PHP) with Scupper's own analysis. Until the engine matches them on our benchmark, they stay available as an **optional cross-check in development only**, never as a runtime dependency.

## Why our own engine

- **No dependence on other tools' release cycles, bugs or scope.**
  - knip needs Node 20+, and fails to load some framework configs: it couldn't load a Nuxt 2 config in M1.
  - shipmonk can't resolve Laravel's `'Controller@method'` routes under a group namespace.

  We worked around both in M1. With our own engine we fix the cause instead.
- **One model for every language.** Each detector has its own output format, its own idea of "used", and its own configuration. Our evidence layer (tiers, routes, conventions) has to translate all of that today.
- **Removal needs the same facts as detection.** M2 has to know the exact span of each declaration, the imports that point at it, and what becomes dead after it goes. Detectors don't expose that; our own index will.
- **One install.** No PHP or Node toolchain is needed just to analyse, and nothing is installed per project. Scupper still uses the project's own toolchain to *verify* changes (build and tests in the sandbox), because that's the project's own definition of "works".

## What we do depend on

**Parsing only: [tree-sitter](https://tree-sitter.github.io/) grammars.** They're MIT-licensed, pinned, and turn source text into syntax trees: no analysis, no opinion on what's used.

Writing our own parsers for TypeScript, JavaScript, Vue SFC, PHP and Blade would take months and would be worse. The analysis on top of the trees (symbols, resolution, reachability, framework rules) is all ours.

A spike on 5 December 2026 measured the parsing speed:

| Input | Files | Time |
|---|---:|---:|
| A Laravel app's `app/` | 327 PHP files | 0.11 s |
| A Nuxt app | 244 TS files | 0.12 s |

Parsing won't be the bottleneck.

## Architecture

```
parse → index → resolve → entry points → reachability → candidates → evidence/tiers (M1, unchanged)
```

1. **Parse.** tree-sitter per file:
   - TS/TSX/JS/JSX;
   - the `<script>` blocks of `.vue` and `.svelte` files;
   - PHP;
   - Blade directives and `{{ }}` expressions, run through the PHP grammar.
2. **Index (per language).** For each file:
   - **Declarations:** files, exports, classes, functions, methods, properties, constants, enum cases. Each has an exact byte and line span, including its docblock, because removal (M2) needs it.
   - **Module edges:** `import`/`export … from`/`require`/dynamic `import()` with literal paths; PHP `use`, `new X`, `X::`, `X::class`, type hints and `instanceof`.
   - **References:**
     - identifiers;
     - member accesses (`->name`, `::name`, `obj.name`);
     - string literals that look like class names, routes, view names or file paths;
     - template references (Vue component tags, Blade `@include`/`<x-component>`).
3. **Resolve.**
   - **TS/JS:** module resolution done the way Node and bundlers do it:
     - `tsconfig` `paths`/`baseUrl`;
     - extensions and `index` files;
     - `package.json` `exports`/`main`;
     - framework aliases (`~`, `@`, `#imports`).
   - **PHP:** namespaces + `use` aliases + PSR-4/classmap autoload from `composer.json` → file.
4. **Entry points.** Code is alive if it's reachable from an entry point. Our framework plugins declare those entry points, and every plugin is our own code:
   - **Package:** `package.json` `main`/`bin`/`exports`/`scripts`, and `composer.json` `bin`/`autoload.files`.
   - **Tests:** test-runner globs (vitest/jest/mocha/playwright/cypress, PHPUnit/Pest).
   - **Tooling:** tool configs (`*.config.*`, rc files) and what they reference by name: plugins, presets, loaders.
   - **Nuxt 2/3/4:**
     - `pages/`, `layouts/`, `middleware/`, `plugins/`, `server/`, `app.vue`;
     - auto-imported `components/`, `composables/`, `utils/`;
     - the `modules` and `css` entries in `nuxt.config`;
     - i18n `langDir` and locale files.

     The config is parsed, not executed. That fixes M1's "couldn't load nuxt.config" problem for good.
   - **Next.js:** `app/`, `pages/`, `middleware`, `next.config`.
   - **Vue CLI / Vite:** `index.html` entry, `main.*`, `router` `component:` imports, `Vue.component(...)`/`app.component(...)` registrations, `require.context`/`import.meta.glob` patterns, expanded against the file list.
   - **Laravel:**
     - routes in every style, our M1 route parser moved here;
     - service providers (`config/app.php`, `bootstrap/providers.php`);
     - console commands, schedule, events/listeners, policies, middleware;
     - Blade views (`view('a.b')` → `resources/views/a/b.blade.php`) and components;
     - Eloquent conventions (scopes, accessors, relationships, `boot*`);
     - migrations, seeders and factories as entry points.
5. **Reachability.** This is whole-graph analysis like Meta's SCARF, which deleted about 50% more than per-symbol analysis because dead *cycles* count as dead.
   - **Files and exports:** start from the entry points and walk module edges and references, then report the files and exports never reached.
   - **Class members (PHP, TS classes):** v1 is name-based and conservative. A method is used if any reachable code calls `->name(` or `::name(` on anything, or names it in a string. That over-approximates usage, so it finds less than PHPStan's typed analysis, but it errs toward keeping code. Later steps add light type inference, which finds more without guessing:
     1. `$this`, `self`, `static`, `parent`;
     2. `new X`;
     3. typed parameters, properties and return types;
     4. `@var`/`@return` docblocks.
   - **Dependencies:** packages in `package.json`/`composer.json` that no reachable file imports, and that no script or config names.
6. **Candidates → evidence → tiers.** Unchanged from M1. The engine's facts (spans, why something is unreached) feed the evidence, and some checks we do today by text search become precise graph facts.

## Correctness strategy

- **Golden fixtures per language and framework.** These are small repos with planted dead code *and* planted tricky live code: string dispatch, `import()`, globs, Laravel magic, Blade-only usage. Every rule has a fixture that fails without it.
- **Benchmark against the old detectors, in development only.** On the same repositories, compare our candidates with knip's and shipmonk's.
  - **Anything they report and we don't** is reviewed. Either it's a gap in our engine (add a rule), or it's live code they got wrong. We already know 234 such cases from M1.
  - **Anything we report and they don't** is reviewed for false positives.
  - When the differences are only reviewed-and-explained cases, the old adapters are deleted.
- **Precision first.** Tier A must stay at 95% or better. That held at 100% (29 of 29) in M1 after the review. A missed dead method costs nothing; a deleted live one costs trust.

## Language of implementation

**Rust** (decided 5 December 2026), as a library crate (`scupper-engine`) that the `scupper` binary links; `scupper engine analyse` prints its candidate JSON. Three reasons:

- **Install:** it ships as one binary (cargo, and later Homebrew or GitHub releases), so users of the languages it analyses need no other runtime.
- **Scale:** it stays fast and light on big monorepos.
- **Fit:** tree-sitter is native to Rust, and Jackline's kernel is Rust too.

Since 5 December 2026 the rest of Scupper (evidence, tiers, reports, the journal and `fix`) is Rust too, in the `scupper` crate; the earlier Python layer is gone.

## Milestones (replacing M2 in PLAN.md)

| # | Milestone | Done when |
|---|---|---|
| **E1** | Core + TS/JS module graph: parse, index, resolve, entry points from `package.json`/tests/configs, unused **files and exports** | On the TS fixtures and the two Vue/Nuxt partner repos: every difference from knip is reviewed and explained |
| **E2** | Framework plugins for TS/JS: Nuxt 2–4, Vue CLI, Vite, Next | Same, including the Nuxt 2 repo knip couldn't load |
| **E3** | PHP: namespaces, PSR-4, classes and members (name-based), Laravel plugin with routes moved in from M1 | On the Laravel fixtures and both partner APIs: every difference from shipmonk is reviewed |
| **E4** | Unused dependencies (npm and Composer) | No dependency in tier A that a script, config or tool needs |
| **E5** | Light PHP type inference; remove the knip/shipmonk adapters | Benchmark differences are all explained; the adapters and the PHP/Node tool installs are gone |

After E5, the removal milestones (old M2 onward) continue on top of the engine's spans.
