# E4 findings: unused dependencies

The engine now reports unused packages for **npm** (`package.json`), **Composer** (`composer.json`) and **Python** (`pyproject.toml`: PEP 621, optional dependencies, dependency groups and Poetry; plus `requirements*.txt`).

## How a package counts as used

1. **Live code imports it.** Reachability decides "live". A package that only dead code imports is still reported, flagged `only_dead_code`, and its tier B question says to remove it together with that code.
2. **Something outside the code uses it:**

   | Source | npm | Composer | Python |
   |---|---|---|---|
   | Binaries run by scripts | `package.json` scripts, with exact `bin` maps from `node_modules` when installed | composer `scripts` | — |
   | Config, CI and tooling files | `.*rc`, `*.config.*`, CI workflows, Makefile, Dockerfile, the rest of `package.json` | the same, plus Laravel `config/*.php` and `.env*` | the same; `pyproject`/`setup.cfg` tool sections only (`[tool.x]`), never the dependency lists |
   | Conventions | `eslint-plugin-x` named as `x` / `plugin:x`, `jest-environment-x` as `x`, Prettier and Vue CLI plugin autoloading, a declared plugin keeps its host | Laravel auto-discovery (`extra.laravel`), driver names (`s3`, `mailgun`, `meilisearch`, `beanstalkd`, ...), `doctrine/dbal` for `->change()` migrations, `phpunit.xml`, helper-file packages, Composer plugins | `pytest-*`, `flake8-*`, `types-*`, `*-stubs`; pytest when there are tests; Django apps named in settings strings |
   | Implicit by file type | `typescript` (TS files), `sass`/`less`/`stylus` (styles, including `<style lang>`), Vue SFC compilers and loaders, `postcss` (bundler peer) | — | — |
   | Stylesheets | `@import`/`@use`/`url(~pkg/...)` | — | — |
   | Peers | peer dependencies of used packages (needs `node_modules`) | — | — |
   | Import names | — | PSR-4/PSR-0 namespaces from `vendor/composer/installed.json` (required) | from the virtualenv's `top_level.txt`/`RECORD` when present, else a table of known names and conventions |

**`@types/*` are never reported on their own.** They go with the package they type.

## On the five design-partner repositories

There are 42 candidates in total. Dependencies are never tier A: someone confirms them, because tools can load packages in ways no file shows.

| Repository | Unused packages | Examples |
|---|---:|---|
| API 1 (Laravel 10) | 2 | a translations package, a static-analysis extension with no PHPStan config |
| API 2 (Laravel 8) | 6 | a scraper, a payments SDK, a browser-testing package, a pinned transitive JWT library, `cross-env` with no scripts using it |
| Shop 1 (Nuxt 4) | 2 | `vue-virtual-scroller` (mentioned only in a comment since the Nuxt 4 port), `cookie` |
| Admin (Vue CLI 4) | 24 | jQuery, xlsx, a Quill editor, font packages, Vue 2 class-component helpers, Bulma widgets, an unconfigured `husky` |
| Shop 2 (Nuxt 2) | 8 | `@nuxt/typescript-runtime` (the scripts run `nuxt`, not `nuxt-ts`), `@nuxtjs/dotenv`, `nanoid` |

**Every reported package was checked against the code and config:** no imports, no config or script names it. Each false positive found on the way became a rule with a fixture:

- Prettier plugin autoloading;
- Vue CLI plugin autoloading;
- `postcss` as a bundler peer;
- `jest-environment-jsdom` named as `jsdom`;
- `nuxt-ts`;
- Laravel drivers in `config/`;
- `doctrine/dbal` for `->change()` migrations;
- `[tool.x]` sections;
- pytest with tests;
- short package names that are generic words (`lang`, `http`) don't count as mentions.

The rest of the engine's results are unchanged from E1: same candidates, same tiers.

## Limits

- **Composer** needs `vendor/composer/installed.json` to map packages to namespaces. Without it, Composer packages are skipped with a warning.
- **Python import names:** without a virtualenv, they come from a table plus conventions (`python-dateutil` → `dateutil`). An unusual mapping can make a used package look unused, but it's tier B, so a person confirms.
- **Unlisted packages** (imported but not declared) aren't reported: that's a missing dependency, not dead code.
