# Configuration

Scupper works without configuration. To change its rules, add `scupper.toml` to the repository root.

```toml
[scan]
min_age_days = 30          # code changed more recently is never tier A

[keep]
symbols = ["App\\Legacy\\*", "src/sdk/*"]   # always tier C
marker = "@scupper-keep"   # a comment right above a declaration keeps it
```

## `[scan]`

`min_age_days`
:   Code whose lines changed within this many days, or that has uncommitted changes, is tier B at most. Default `30`. Must be zero or more.

## `[keep]`

`symbols`
:   Glob patterns matched against each candidate's symbol and its file. `*` matches any text, including `/` and `\`. A match makes the candidate tier C, "kept by configuration". In TOML strings, write a PHP namespace separator as `\\`.

`marker`
:   The text that, in a comment right above a declaration, keeps it. Default `@scupper-keep`.

## Environment

`SCUPPER_HOME`
:   Where Scupper keeps its journal and fix work directories. Default `~/.scupper`.
