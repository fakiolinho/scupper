# TypeScript and JavaScript

## What's found

- **Files** no entry point reaches.
- **Exports and types** no other file imports, and exports only used in their own file (the `export` keyword is removed, the code stays).
- **Declarations** in a used file that nothing in it uses.
- **Class members** never referenced by name.
- **Dependencies** in `package.json` that no file, script or config uses.

## Entry points

The engine starts from `package.json` (`main`, `module`, `exports`, `bin`, scripts), framework conventions (Nuxt pages, layouts, plugins and auto-imports; Next.js routes), configs (`vite.config`, `nuxt.config`, `vue.config`, test configs) and test files.

Module resolution follows `tsconfig.json`/`jsconfig.json` `paths` and `baseUrl`, Vite and Webpack aliases, and `index` files.

## Vue and Svelte

Single-file components are parsed with their `<script>` blocks. Components used as tags in templates count as used, in both `PascalCase` and `kebab-case`.

## Verification

The node version comes from `.nvmrc`, `.node-version` or `engines.node`. The checks are your own scripts (`typecheck`, `build`, `test`). A project with none of them can't be verified beyond the engine's re-check, and its sets say so.
