# Tier rules

Scupper collects reasons of two kinds for every candidate: reasons to **keep** it and **questions** to ask first. Any keep reason makes it tier C. Otherwise, any question makes it tier B. A candidate with neither is tier A. Every reason is shown, in the report and in `--json`.

Some code never becomes a candidate at all: the engine itself keeps what frameworks call by convention (Laravel's `$casts`, `boot*` and `scope*` methods, accessors; Nuxt pages; Django settings references), so it doesn't show up in any tier.

## Keep (tier C)

| Rule | Reason shown |
|---|---|
| A keep pattern or marker matches | kept by `<pattern>` / kept by `` `@scupper-keep` comment `` |
| The name appears elsewhere the way code would use it | named in N other places, e.g. `file:line` |
| A Laravel route uses it | used by a route: `routes/web.php:12` |
| An installed package names it | an installed package uses it by name: `vendor/...` |
| A framework convention applies | framework convention: ... |
| A PHP magic method | `__toString` is a magic method PHP calls implicitly |
| A test file | test file: test runners run it by name, nothing imports it |
| A build or lint tool config | tool config file: build and lint tools load it by name |
| A package that looks like a plugin, preset, loader or polyfill | ... looks like a plugin, preset, loader or polyfill that tools load by name |

## Ask first (tier B)

| Rule | Question |
|---|---|
| No git history | no git history, so its age is unknown |
| Uncommitted changes | has uncommitted changes |
| Changed within `min_age_days` | changed N days ago: it may not be wired up yet |
| An enum case | enum values can be stored in databases or sent to other systems |
| A method declared by an interface | interface method: every implementation would have to change too |
| An Eloquent relationship | Eloquent relationship: requests can load it by name and JSON exposes it to other apps |
| A constructor | an unused constructor usually means the whole class is unused |
| A controller action without a route | controller action with no route found: is it routed somewhere we can't see? |
| It implements or overrides another member | it implements or overrides `X`: remove them together, or neither |
| A dependency | tools can load packages by name; check the build and CI scripts before removing it |
| A dependency only dead code uses | only dead code uses it: remove it together with that code |
| A file the parser couldn't fully read | the file has syntax the parser couldn't read, so the analysis may be incomplete |
| A test helper | looks like a test helper: tests may load it by path or through mocking |
| A stylesheet or data file | stylesheets and data files can be loaded by path at runtime |

## Tier A

No keep reason and no question: no references, not framework-wired, older than `min_age_days`, and parsed cleanly. Tier A candidates have no reasons listed; the engine's `reason` says why the code is unreachable.
