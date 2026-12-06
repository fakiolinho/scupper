# Evidence and tiers

A candidate is what the engine found unreachable. That's not proof: code can be reached by name from places no static analysis sees. Scupper checks each candidate for evidence, then gives it a tier.

## Evidence

**Text references.** The candidate's name is searched across the repository's other files, the way code would name it: a method as `->name(` or `.name(`, a class by its short name or file path, an export by its import. This is the "grep safety net" from Meta's SCARF. Docs, lockfiles, binaries and the candidate's own file don't count, and neither do references from files that are themselves dead.

**Framework wiring.** Laravel routes in every style (including `'Controller@method'` under a group namespace), naming conventions (`boot*`, `scope*`, accessors, `$casts`, `$redirectTo`), Eloquent relationships, and public properties used as Blade variables.

**Installed packages.** A member that something in `vendor/` names, such as a framework hook or a package option.

**Tooling.** Test files and helpers, tool configs, and packages that tools load by name.

**Git history.** When each candidate's lines last changed, and whether they have uncommitted changes.

**Engine health.** Whether the files involved parsed cleanly.

## Tiers

The output names each tier by what to do with it: **A** is "safe to remove", **B** is "check first", **C** is "keep".

| Tier | Meaning | What happens |
|---|---|---|
| **A** | No references of any kind, not framework-wired, older than 30 days | Removed by `scupper fix` |
| **B** | Probably dead, but one question first | Reported with the question |
| **C** | Keep: something references it, or it isn't the kind of code Scupper removes | Never touched |

Every tier B and C candidate comes with its reasons, in the report and in `--json`. Some examples:

- **C:** "named in 3 other places, e.g. resources/js/app.js:41", "used by a route: routes/web.php:12", "kept by `@scupper-keep` comment".
- **B:** "changed 12 days ago: it may not be wired up yet", "enum values can be stored in databases or sent to other systems", "controller action with no route found: is it routed somewhere we can't see?".

The full list is in [Tier rules](../reference/tier-rules.md).

## Precision over recall

Tier A is what gets removed, so it has to be right. Any plausible reference keeps a candidate out of tier A. On five production repositories, every tier A candidate was checked by hand and was dead; see the [findings](../M1-findings.md).
