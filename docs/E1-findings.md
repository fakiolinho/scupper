# E1 findings: Scupper's own engine on real repositories

The engine is `engine/`, written in Rust. It parses with tree-sitter and runs Scupper's own indexing, resolution, entry points and whole-graph reachability for **TypeScript/JavaScript (including Vue and Svelte), PHP and Python**. It is now the default detector: `scupper scan` no longer needs knip, PHPStan, `node_modules` or `vendor/`.

Runs on 5 December 2026 against the same five design-partner repositories as M1, named here by stack only.

## Speed

| Repository | Files indexed | Engine alone | Full `scupper scan` (E1) | Full scan with knip/shipmonk (M1) |
|---|---:|---:|---:|---:|
| API 1 (Laravel 10) | 656 PHP | 0.25 s | 5.7 s | 24 s |
| API 2 (Laravel 8) | 1,237 PHP | 0.61 s | 10.8 s | 31 s |
| Shop 1 (Nuxt 4) | 964 TS/Vue | 0.58 s | 0.9 s | 13 s |
| Admin (Vue CLI 4) | 1,442 JS/Vue | 0.47 s | 3.7 s | 15 s |
| Shop 2 (Nuxt 2) | 347 TS/Vue | 0.47 s | 0.8 s | 11 s |

The engine times are release builds. The rest of a full scan is the evidence checks: git blame per candidate, and the `vendor/` pass for PHP.

There were zero parse errors across all five repositories.

## What it finds

| Repository | Candidates | Tier A | Tier B | Tier C |
|---|---:|---:|---:|---:|
| API 1 | 35 | 23 | 10 | 2 |
| API 2 | 41 | 29 | 2 | 10 |
| Shop 1 | 5 | 0 | 3 | 2 |
| Admin | 40 | 16 | 1 | 23 |
| Shop 2 | 16 | 6 | 0 | 10 |

Compared with M1 (knip and shipmonk plus the same evidence checks):

- **Far fewer candidates: 137 instead of 1,486.** Most of what the old detectors reported was live code that only the evidence layer then caught: Laravel routes, Nuxt config files, test specs, tooling. The engine models those entry points itself, so they never become candidates.
- **More tier A: 74 instead of 29.** The engine finds whole dead files and classes, such as unused controllers, form requests, mailables, jobs, Vue components, models and translation files. The old detectors reported unused class members but never unused PHP files.

## Precision

Every tier A item was checked by hand against the code. Each false positive found during the work became a general rule with a fixture test:

| False positive | Rule |
|---|---|
| Laravel Mix config names `'resources/js/app.js'` without `./` | Root- and source-relative path strings count; Mix, gulp and Grunt files are tool configs |
| Middleware `handle` and observer `updating`/`created` | Laravel's convention methods are kept |
| Trait methods of an Eloquent model (`getKeyType`, `bootUsesUuid`) | Traits of framework-rooted classes keep all their members |
| `nuxt.config` locals reported unused | Tool configs are public: their default export is used |
| Nuxt 2 `store/`, `@nuxtjs/router`'s `router.js`, `langDir: '~/locales/'` | Nuxt conventions, and directories named in config strings |
| `.eslintrc.js` destructured `require` | CommonJS no longer marks every top-level name as exported |
| `[Symbol.iterator]` methods | Computed member names are kept |
| Lazy routes `import(/* webpackChunkName */ '…')` | Comments in call arguments are skipped |
| A decorator-registered Python route | Decorated top-level functions are alive whenever their module runs |
| A method implementing an interface method | Tier B: "remove them together, or neither" |
| Two dead `LoginController`s naming each other | References from dead files don't count in the evidence check (SCARF's rule) |

**The final tier A held up: none of the 74 items turned out to be alive.**

The engine also catches things text search can't. In API 2, three middleware classes are named only in commented-out lines of `Kernel.php`, and two mailables only in commented-out `new` calls. The engine reads syntax, so comments don't count as uses.

## Engine vs. knip and shipmonk (`scupper compare`)

**API 1:** 11 items both report, 24 only the engine reports (dead files), and 298 only shipmonk reports. Of those 298, the evidence layer had put just 6 in tier A:

- **Five static properties of a constants class.** The engine reports the whole file as dead instead.
- **One property that is written but never read.** This is a real gap: the engine counts any write (`$this->x = …`) as a use. Write-only detection is on the list.

**Shop 1:** 5 items both report, none only the engine, and 178 only knip. None of those 178 reached tier A: they're Nuxt-loaded files and test files, plus code changed in the last 30 days.

## Not yet

- **Unused dependencies:** milestone E4.
- **Write-only properties:** see the gap above.
- **Typed member resolution:** milestone E5. Members are matched by name today, which keeps any member whose name is used anywhere.
- **Python module-level variables:** not reported yet.
- **Python repositories:** none among the design partners. Python is covered by the golden fixture and by dogfooding on Scupper itself, which reports no dead code.
