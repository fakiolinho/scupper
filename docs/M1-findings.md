# M1 findings: evidence and tiers on five real repositories

Scans run on 5 December 2026 against five design-partner repositories. The repositories are named here by stack only. The two front ends without `node_modules`, and the Laravel 8 API without `vendor/`, were cloned into a scratch directory and installed there (`--ignore-scripts` / `--no-scripts`). Scupper never wrote to the original checkouts.

| Repository | Stack | Candidates | Tier A | Tier B | Tier C | Scan time |
|---|---|---:|---:|---:|---:|---:|
| API 1 | Laravel 10 | 310 | 6 | 11 | 293 | 24 s |
| API 2 | Laravel 8 | 410 | 7 | 6 | 397 | 31 s |
| Shop 1 | Nuxt 4 / Vue 3 | 183 | 0 | 52 | 131 | 13 s |
| Admin | Vue 2 (Vue CLI 4) | 283 | 16 | 18 | 249 | 15 s |
| Shop 2 | Nuxt 2 | 300 | 0 | 15 | 285 | 11 s |
| **Total** | | **1,486** | **29** | **102** | **1,355** | |

## Tier A precision

**Every tier A candidate was checked by hand against the code.** Tier A is what M2 will remove automatically, so it's the number that matters.

- **Final rules: 29 of 29 correct (100%).**
- **Before the last fix: 29 of 30 (96.7%).** The miss was an Eloquent relationship (`belongsTo`) with no references in the repository. Relationships can still be loaded by name from requests, or serialised as `snake_case` for a front end in another repo, so they are now tier B.
- **The M1 exit criterion** (owners agree that at least 95% of tier A is dead) is met on our own check. It still needs the owners' confirmation.

Earlier iterations of the rules had much worse tier A results. Each false positive led to a general rule, not a special case:

| False positive in tier A | Count | Rule added |
|---|---:|---|
| Laravel `'Controller@method'` routes under a namespace from `RouteServiceProvider` | 234 | Route parser matching by short class name, covering string, array, resource, controller-group and invokable routes |
| `$redirectTo` on Auth controllers (read via `property_exists` in the framework) | 8 | Any installed package in `vendor/` that names the member counts as a reference |
| Package option properties (`$revisionEnabled` from a revisions package) | 9 | Same `vendor/` check |
| `boot{Trait}` on an Eloquent trait | 1 | Laravel naming conventions: `boot*`/`initialize*`, `scope*`, `get*Attribute`/`set*Attribute` |
| Mailable public property used as a Blade variable | 1 | Properties are also searched as `$name` in `*.blade.php` |
| Test specs and tool configs reported as unused files (Vue CLI 4) | 200+ | Test files and `*.config.*`/rc files are kept: tools load them by name |
| Packages loaded by convention (`@vue/cli-plugin-*`, `*-loader`, `core-js`, `husky`) | 15+ | Tooling packages are kept; every other dependency is tier B |
| knip couldn't load `nuxt.config.ts` (Nuxt 2) | all | A detector config error caps the whole run at tier B |
| An Eloquent relationship | 1 | Relationships are tier B |

## What tier A found (examples)

- **Unused constants:** shipping-cost statics that nothing reads, in two APIs and the admin front end.
- **Unused methods:** a framework hook from an older Laravel version that the current framework no longer calls, plus helper methods no code calls.
- **Unused files:** 8 Vue components in the admin that nothing imports or registers. There is no `require.context` or `Vue.component` registration for them.
- **A written-but-never-read property** in a console command.

## Why the Nuxt shops have no tier A

- **Shop 1** is on a branch that migrated everything to Nuxt 4 in the last 30 days. Every candidate was changed recently, so all of them are tier B: "it may not be wired up yet". That is the rule working as designed. `min_age_days` in `scupper.toml` can lower the threshold when the owner wants to.
- **Shop 2:** knip couldn't load its `nuxt.config.ts` (it reads environment variables at load time), so nothing from that run is trusted beyond tier B. **M2 follow-up:** load Nuxt configs with a stub environment.

## Performance

- The `vendor/` check first used one `grep -F` with every candidate name. That took 258 s on a 318 MB `vendor/`.
- A single Python pass with one byte-level regex takes about 9 s, whatever the number of candidates.
- Full scans now take 11–31 s per repository.

## Bugs found and fixed along the way

- **Uncommitted changes missed:** the first line of `git status --porcelain` was trimmed, which cut its significant leading space, so the first dirty file was never treated as uncommitted.
- **Keep marker leaking:** a `@scupper-keep` comment applied to any of the 3 lines above a declaration, so it leaked onto the next method. It now applies only to the comment block directly above.
- **Old Node versions:** knip 6 needs Node 20 or newer. Projects pinned to Node 16 are now analysed on Node 20, with a warning.
