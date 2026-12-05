# Candidate kinds

| Kind | TS/JS | PHP | Python |
|---|---|---|---|
| `file` | unreachable files | unreachable files (unused classes) | unreachable modules |
| `export`, `type` | unused exports and types, and exports only used in their own file | — | — |
| `function`, `class`, `variable` | unused non-exported declarations | unused functions and classes in a used file | unused functions and classes |
| `method`, `property`, `constant`, `enum_member` | unused class members | unused members and enum cases | unused methods |
| `class_member` | other class members | — | — |
| `dependency`, `dev_dependency` | unused npm packages | unused Composer packages | unused PyPI packages |

Symbols identify a candidate:

| Language | Symbol |
|---|---|
| TS/JS | `src/lib/format.ts#formatDate`, `src/lib/format.ts#Formatter.parse` |
| PHP | `App\Http\Controllers\OrderController::export` |
| Python | `app/billing/tasks.py#retry_invoice` |

A candidate's **id** is the first 12 hex characters of the SHA-1 of its language, kind, file and symbol. It stays the same across runs as long as the code doesn't move to another file.
