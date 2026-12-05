# M0 findings: first scans of real repositories

Scans run on 5 December 2026 on two design-partner repositories (named here by stack only) with knip 6.52.0, PHPStan 2.4.0 and shipmonk/dead-code-detector 1.5.0. Neither repository was modified: `git status` was clean before and after.

| Repository | Stack | Time | Candidates |
|---|---|---|---|
| Shop 1 | Nuxt 4 + Vue, Node 22 | 3.6 s | 183: 101 files, 63 exports, 14 types, 5 dependencies |
| API 1 | Laravel 10, PHP 8.3 | 6.8 s | 310: 262 methods, 35 properties, 13 enum cases |

Replaying a recorded scan (`scupper replay`) reproduced the same candidates in under 0.1 s, with no detector run.

## What the raw numbers hide (input for M1)

The detector output is **not** safe to act on as it is. Three patterns showed up straight away. Each maps to an M1 evidence check.

1. **Laravel string routes (API 1).** The routes use the pre-Laravel-8 syntax `'BrandsController@index'`, and the controller namespace comes from `RouteServiceProvider` (`$namespace`) and route groups. shipmonk resolves `Controller::class` and fully qualified strings, but not unqualified names under a group namespace. So routed controller actions (`index`, `show`, `apiResource` methods) are reported as dead. That is most of the 262 methods.
   - **M1:** resolve route namespaces ourselves. Read `RouteServiceProvider` and the group `namespace` options, then mark matching controller methods as used, or feed the used methods to shipmonk as a usage provider.
2. **Nuxt runtime-loaded files (Shop 1).**
   - The i18n locale files under `i18n/locales/**` are loaded by `@nuxtjs/i18n` through config globs and lazy loading.
   - The SCSS partials are pulled in through `nuxt.config` `css` and `@use`.

   knip reports both as unused files.
   - **M1:** framework rules. Read `nuxt.config` i18n/css settings, and generate knip `entry`/`ignore` config for them automatically. Text search will also catch most of these: the locale directory and the SCSS paths appear in config.
3. **Analysis gaps in PHP.** PHPStan also reported 64 errors that aren't dead code. Examples are `property.notFound`, `function.notFound` and `class.notFound`. Each one means the analysis of that file is incomplete, so dead-code results in those files deserve lower confidence.
   - **M1:** demote candidates in files with analysis errors.

Also noted:
- knip needs the project's own Node major version: Nuxt 4's vitest config fails to load on Node 20. Scupper now picks the version from `.nvmrc` through nvm. This is covered by a unit test.
- API 1 has a `package.json` (front-end assets) but no `node_modules`. The TS scan is skipped with an install hint rather than failing.
