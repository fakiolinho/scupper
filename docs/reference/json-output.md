# JSON output

## `scupper scan --json`

```json
{
  "run_id": "scan-20261205-172045-fb9015",
  "root": "/work/shop-api",
  "config": { "min_age_days": 30, "keep": [], "keep_marker": "@scupper-keep" },
  "tiers": { "A": 23, "B": 12, "C": 2 },
  "candidates": [
    {
      "language": "php",
      "kind": "method",
      "symbol": "App\\Http\\Controllers\\OrderController::export",
      "file": "app/Http/Controllers/OrderController.php",
      "line": 88,
      "detector": "scupper",
      "reason": "no reachable code calls a method named `export`",
      "details": {
        "start_byte": 2810, "end_byte": 3544, "lines": 21,
        "removal": "declaration"
      },
      "tier": "A",
      "reasons": [],
      "evidence": {
        "text_refs": [],
        "text_ref_count": 0,
        "age": { "age_days": 511 }
      }
    }
  ],
  "errors": [],
  "warnings": [],
  "engine": { "frameworks": ["laravel"], "languages": { "php": { "files": 412, "lines": 31250 } }, "total_ms": 640 },
  "seconds": 2.1
}
```

`details.removal` is `file`, `declaration`, `export_keyword` or `none: <why>`; see [Removal](../concepts/removal.md). Fields inside `evidence` depend on the candidate and may grow.

## `scupper fix --json`

```json
{
  "run_id": "fix-20261205-174512-4d5e6f",
  "scan_run_id": "scan-20261205-174512-1a2b3c",
  "root": "/work/shop-api",
  "head": "3f2a91c0d4...",
  "workdir": "/home/you/.scupper/fixes/fix-20261205-174512-4d5e6f",
  "sets": [
    {
      "name": "php-app-http-1",
      "language": "php",
      "size": 14,
      "depth": 0,
      "status": "verified (php php-lint, php artisan-boot)",
      "edit": { "shortstat": "8 files changed, 279 deletions(-)", "patch": ".../patches/php-app-http-1.patch", "edit": { "removed": ["…"], "deleted_files": [], "imports_removed": [], "skipped": [] } },
      "recheck": { "ok": true, "parse_errors": 0, "still_reported": [] },
      "baseline": { "php": { "install_ok": true, "checks": { "php-lint": true, "artisan-boot": true, "artisan-routes": false, "test": false } } },
      "verify": { "php": { "ok": true, "problems": [], "checks": { "php-lint": true, "artisan-boot": true, "artisan-routes": false, "test": false } } }
    }
  ],
  "skipped": [],
  "seconds": 552.0
}
```

A set's `status` starts with `verified`, `failed`, `unverified` or `edited` (with `--no-verify`).
