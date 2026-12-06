# Verification

Each change set is verified in Docker against a **baseline**: the same checks on the untouched code.

## The rule

> A set passes if every check that passed on the baseline still passes.

A check that already failed (a broken build) can't count for or against a change, so projects don't have to be perfectly green to benefit.

**Test suites are compared test by test** when they report per-test results (PHPUnit and Pest, through JUnit). A suite where 8 of 602 tests already fail still proves something: the change set passes if none of the 594 tests that passed before fails now. The status says so: `verified (php test (594 of 602 tests))`. A set's status names the checks that proved it:

```text
✔ php-app-http-1: verified (php php-lint, php artisan-boot)
```

If the baseline has no passing checks at all, the set is **unverified** and says why.

## Checks by language

=== "TypeScript / JavaScript"

    - **Image:** `node:<major>-bookworm`, from `.nvmrc`, `.node-version` or `engines.node`.
    - **Install:** the lockfile decides: `pnpm install --frozen-lockfile`, `yarn install --frozen-lockfile`, `npm ci`, or `npm install` without a lockfile.
    - **typecheck:** a `typecheck`/`type-check` script, or `tsc --noEmit` when TypeScript is installed.
    - **build:** the `build` script.
    - **test:** the `test` script, unless it's npm's placeholder.

=== "PHP"

    - **Install:** `composer install --no-scripts --ignore-platform-reqs` in the `composer:2` image.
    - **Image for the checks:** `php:<version>-cli`, from the locked Laravel version (Laravel 8 → PHP 8.0, 10 → 8.2, 11 → 8.3) or `require.php`. Old applications fail on the newest PHP for reasons unrelated to the change.
    - **php-lint:** `php -l` on every PHP file.
    - **artisan-boot:** the application boots (`php artisan list`), for Laravel.
    - **artisan-routes:** every route resolves (`php artisan route:list`), for Laravel.
    - **test:** PHPUnit or Pest, compared test by test. When the suite uses a database (`DB_CONNECTION` in `phpunit.xml`, `.env.testing` or `.env.example`), a fresh one runs next to it on a private network, under every host name the project uses (`DB_HOST`) and with the credentials `phpunit.xml` sets:
        - **MySQL / MariaDB:** `mysql:8.0`; `pdo_mysql` is built from the PHP image's bundled sources.
        - **PostgreSQL:** `pgvector/pgvector:pg16` (Postgres 16 with pgvector, and the contrib extensions such as `pg_trgm`); `pdo_pgsql` is built after installing `libpq-dev`.

=== "Python"

    - **Image:** `python:3.12-slim`.
    - **Install:** `pyproject.toml` or `requirements*.txt`.
    - **compile:** `python -m compileall` on the project.
    - **test:** pytest, when the project uses it.

## The sandbox

The clone is mounted read-only and copied inside the container. Containers have a memory limit, no new privileges, and a time limit per run. Package caches are kept in named Docker volumes, so repeated runs install quickly.

!!! note "Network"
    Installs need the network. Verification runs your project's install and test commands, so run `scupper fix` on code you trust, the same as running its tests.
