# Python

## What's found

- **Modules** no entry point imports.
- **Functions and classes** nothing uses.
- **Methods** never referenced by name.
- **Dependencies** in `pyproject.toml` or `requirements*.txt` that nothing imports.

## Entry points

`[project.scripts]` and other entry points in `pyproject.toml`, `__main__.py`, `manage.py`, Django settings (installed apps, middleware, URLconfs) and management commands, and tests.

## Things to know

- Dunder methods (`__str__`, `__eq__`, ...) are always kept.
- A method whose removal would leave an empty class body is skipped.
- Dynamic imports (`importlib.import_module("x." + name)`) are invisible to static analysis. The text search catches many of them; use `@scupper-keep` for the rest.

## Verification

`python:3.12-slim`, the project's install, `compileall`, and pytest when the project uses it.
