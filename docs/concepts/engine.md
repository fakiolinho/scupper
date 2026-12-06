# The engine

Scupper's engine is its own: tree-sitter parses, and everything after that is Scupper's code. It needs no installed toolchain and no project dependencies, and it analyses a typical application in under a second.

## Steps

1. **Walk** the repository, respecting `.gitignore`, and skip vendored and generated directories.
2. **Parse** each file with tree-sitter: TypeScript, TSX, JavaScript, Vue and Svelte single-file components, PHP and Python.
3. **Index** declarations (files, classes, functions, variables, exports, types, members) with their exact byte spans.
4. **Resolve** references: ES imports and re-exports, `tsconfig` paths and aliases, PHP namespaces with PSR-4 autoloading, Python imports.
5. **Find entry points:** `package.json` scripts and `main`/`exports`, framework conventions, configs, routes and tests.
6. **Reach.** Walk the graph from the entry points. A reference only counts once its owner is reachable, so code used only by dead code is dead too (as in Meta's SCARF).
7. **Report** what's left, with spans and the reason.

## Frameworks

| Framework | What the engine knows |
|---|---|
| **Nuxt** 2–4 | pages, layouts, middleware, plugins, server routes, `nuxt.config` modules, auto-imported components and composables |
| **Next.js** | `pages/` and `app/` routes, special files, config |
| **Vue CLI, Vite** | entry files, configs, plugins |
| **Laravel** | routes in every style, service providers, console kernels, config-referenced classes, naming conventions |
| **Django** | settings-referenced apps and middleware, URLconfs, management commands |
| **Test runners** | Jest, Vitest, pytest and PHPUnit tests and their configs |

## Members

Class members are matched by name: a method counts as used if any reachable code calls a method of that name. That's conservative: it can miss dead members, but it doesn't report live ones. A class whose base class is outside the project keeps all its members, because the framework may call them.

A base class that the project only defines **in its tests** counts as outside the project too. Plugins for platforms such as OpenCart or WordPress extend the platform's classes, and their tests stub those classes so the plugin can load; the platform still calls the plugin's `install()`, `uninstall()` or hooks by name.

**PHP: typed receivers.** When the receiver's class is certain, a member access only reaches that class's hierarchy: the class, its ancestors and traits (which may declare the member), and its subclasses (which may override it). A receiver is certain for:

- `$this`, `self::`, `static::` and `parent::`, outside closures, traits and anonymous classes;
- `Foo::member` and `(new Foo)->member`;
- a parameter typed `Foo $x` that the method never writes to;
- a variable written exactly once, by `$x = new Foo(...)`;
- `$this->prop` where the property is declared with a class type (including promoted constructor parameters).

Anything else stays name-based, and so does a typed access whose hierarchy doesn't declare the name, because `__call` or `__get` may forward it anywhere (Eloquent models forward to the query builder this way).

So `$this->archive()` in one class no longer keeps an unrelated class's `archive()` alive. The text-search safety net knows this too: those call sites are reported to the evidence step as *explained*, and don't count as references.

## Parse errors

A file that tree-sitter can't parse cleanly is reported in the warnings. Candidates that depend on it don't go above tier B.

## Running it alone

```bash
scupper engine analyse path/to/repo         # candidates, statistics, warnings (JSON)
scupper engine unused-imports path/to/repo  # import statements none of whose names are used
```

The design and its milestones are in [Engine design](../ENGINE.md).
