# Keeping code

Some code looks dead and isn't: a public SDK, a webhook called by name from another system, a class loaded from a database value. Tell Scupper to keep it.

## A marker comment

Put `@scupper-keep` in a comment right above the declaration:

=== "PHP"

    ```php
    /** @scupper-keep called by the payment provider's webhook by name */
    public function handleRefund(array $payload): void
    ```

=== "TypeScript"

    ```ts
    // @scupper-keep used by the embed script on customer sites
    export function mountWidget(el: HTMLElement) {}
    ```

=== "Python"

    ```python
    # @scupper-keep loaded by name from settings.TASKS
    def nightly_cleanup():
        ...
    ```

The candidate becomes tier C with "kept by a `@scupper-keep` comment". Change the marker text in `scupper.toml` if you like.

## Patterns in `scupper.toml`

```toml
[keep]
symbols = [
  "App\\Legacy\\*",        # a namespace
  "src/sdk/*",             # a directory
  "*::handleWebhook",      # a method name, in any class
]
```

Patterns match a candidate's symbol or its file. `*` matches anything, including `/` and `\`. See [Configuration](../reference/configuration.md).

## Recent code

Code changed in the last 30 days is never tier A: it may be work in progress. Change that with `min_age_days`.
