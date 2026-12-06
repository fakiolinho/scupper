//! Scupper's own dead-code analysis: parse (tree-sitter), index, resolve,
//! find entry points, and run whole-graph reachability for TypeScript/JavaScript
//! (Vue, Svelte), PHP (Laravel) and Python. Never writes anything.
//!
//! - [`analyse`]: candidates (what no entry point reaches), statistics, warnings.
//! - [`unused_imports`]: import statements none of whose names a file uses.

mod deps;
mod imports;
pub mod lang;
mod model;
mod reach;
pub mod walk;

pub use imports::unused_imports;

use std::time::Instant;

use serde_json::{Value, json};

use crate::model::*;
use crate::reach::Reach;

pub fn analyse(root: &std::path::Path, langs: &[&str]) -> Value {
    let started = Instant::now();
    let files = walk::discover(root);
    let mut idx = Index::default();
    let mut frameworks = Vec::new();
    if langs.contains(&"ts") && files.paths.iter().any(|p| lang::ts::is_source(p)) {
        let project = lang::ts::Project::load(root);
        if project.nuxt {
            frameworks.push("nuxt");
        }
        if project.next {
            frameworks.push("next");
        }
        lang::ts::index(&mut idx, root, &files, &project);
    }
    if langs.contains(&"php") && files.paths.iter().any(|p| p.ends_with(".php")) {
        let project = lang::php::Project::load(root);
        if project.laravel {
            frameworks.push("laravel");
        }
        lang::php::index(&mut idx, root, &files, &project);
    }
    if langs.contains(&"py") && files.paths.iter().any(|p| lang::py::is_source(p)) {
        let project = lang::py::Project::load(root);
        if project.django {
            frameworks.push("django");
        }
        lang::py::index(&mut idx, root, &files, &project);
    }
    let indexed = Instant::now();

    let mut reach = Reach::new(&idx);
    reach.run();
    let mut candidates = candidates(&idx, &mut reach);
    let (dep_candidates, dep_warnings) = deps::analyse(root, &idx, &reach, &files);
    candidates.extend(dep_candidates);
    idx.warnings.extend(dep_warnings);

    let mut per_lang = serde_json::Map::new();
    for l in [Lang::Ts, Lang::Php, Lang::Py] {
        let fs: Vec<&File> = idx.files.iter().filter(|f| f.lang == l).collect();
        if fs.is_empty() {
            continue;
        }
        let entry_files: std::collections::HashSet<usize> =
            idx.entries.iter().filter(|(f, _, _)| idx.files[*f].lang == l).map(|e| e.0).collect();
        let name = serde_json::to_value(l).unwrap().as_str().unwrap().to_string();
        per_lang.insert(
            name,
            json!({
                "files": fs.len(),
                "lines": fs.iter().map(|f| f.lines).sum::<usize>(),
                "parse_errors": fs.iter().filter(|f| f.parse_errors).count(),
                "entry_files": entry_files.len(),
                "declarations": idx.decls.iter().filter(|d| idx.files[d.file].lang == l).count(),
            }),
        );
    }
    json!({
        "engine": env!("CARGO_PKG_VERSION"),
        "root": root.to_string_lossy(),
        "frameworks": frameworks,
        "stats": {
            "languages": per_lang,
            "index_ms": (indexed - started).as_millis(),
            "total_ms": started.elapsed().as_millis(),
        },
        "warnings": idx.warnings,
        "candidates": candidates,
    })
}

fn kind_name(d: &Decl, lang: Lang) -> &'static str {
    match d.kind {
        DeclKind::Method => "method",
        DeclKind::Property => "property",
        DeclKind::Constant => "constant",
        DeclKind::EnumCase => "enum_member",
        DeclKind::Type | DeclKind::Interface if lang == Lang::Ts => "type",
        DeclKind::Function => "function",
        DeclKind::Variable => "variable",
        _ => "class",
    }
}

/// Members of project base classes, interfaces and traits that `member` implements or overrides.
fn overridden(idx: &Index, fqn: &std::collections::HashMap<String, Vec<usize>>, member: &Decl) -> Vec<String> {
    let Some(class) = member.parent else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack: Vec<usize> = vec![class];
    let mut seen = std::collections::HashSet::new();
    while let Some(c) = stack.pop() {
        if !seen.insert(c) {
            continue;
        }
        let decl = &idx.decls[c];
        for base in &decl.bases {
            let targets: Vec<usize> = match base {
                Base::Local(n) => idx.files[decl.file].top.get(n).cloned().unwrap_or_default(),
                Base::Imported(f, n) => idx.files[*f].top.get(n).cloned().unwrap_or_default(),
                Base::Fqn(q) => fqn.get(&q.trim_start_matches('\\').to_lowercase()).cloned().unwrap_or_default(),
                Base::External => Vec::new(),
            };
            for t in targets {
                for &m in &idx.decls[t].members {
                    if idx.decls[m].name == member.name {
                        out.push(idx.decls[m].qual.clone());
                    }
                }
                stack.push(t);
            }
        }
    }
    out
}

/// A typed access: where it is (`path:line`), and the classes it can reach (`None`: not certain).
type TypedSite = (String, Option<Vec<usize>>);

fn candidates(idx: &Index, reach: &mut Reach) -> Vec<Value> {
    let mut out = Vec::new();
    // Python: dead members per class, so a removal never leaves an empty class body.
    let mut dead_members: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (id, d) in idx.decls.iter().enumerate() {
        if let Some(p) = d.parent
            && !reach.live_decl[id]
            && reach.live_decl[p]
        {
            *dead_members.entry(p).or_default() += 1;
        }
    }
    let mut fqn: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (id, d) in idx.decls.iter().enumerate() {
        if let Some(q) = &d.fqn {
            fqn.entry(q.to_lowercase()).or_default().push(id);
        }
    }
    // PHP typed accesses by member name: where they are, and which classes they can reach
    // (`None`: not certain). Evidence uses them to discount text matches that are calls to
    // other classes' members of the same name.
    let mut typed: std::collections::HashMap<&str, Vec<TypedSite>> = std::collections::HashMap::new();
    let mut memo: std::collections::HashMap<(String, String), Option<Vec<usize>>> = std::collections::HashMap::new();
    for file in &idx.files {
        for u in &file.uses {
            if let UseKind::TypedMember { class, name, line } = &u.kind {
                let targets = memo
                    .entry((class.to_lowercase(), name.clone()))
                    .or_insert_with(|| reach.typed_targets(class, name))
                    .clone();
                typed.entry(name.as_str()).or_default().push((format!("{}:{line}", file.path), targets));
            }
        }
    }
    for (f, file) in idx.files.iter().enumerate() {
        if reach.live_file[f] || file.path.ends_with(".blade.php") {
            continue;
        }
        let mut decls: Vec<&str> = file
            .top
            .values()
            .flatten()
            .map(|&d| if file.lang == Lang::Php { idx.decls[d].qual.as_str() } else { idx.decls[d].name.as_str() })
            .collect();
        decls.sort();
        out.push(json!({
            "language": file.lang,
            "kind": "file",
            "symbol": file.path,
            "file": file.path,
            "line": Value::Null,
            "reason": "no entry point reaches this file",
            "details": { "lines": file.lines, "declares": decls, "parse_errors": file.parse_errors, "removal": "file" },
        }));
    }
    for (id, d) in idx.decls.iter().enumerate() {
        let file = &idx.files[d.file];
        if !reach.live_file[d.file] || d.kind == DeclKind::ReExport || d.name.is_empty() || d.name == "default" {
            continue;
        }
        let symbol = match file.lang {
            Lang::Ts if d.parent.is_none() => format!("{}#{}", file.path, d.name),
            Lang::Ts | Lang::Py => format!("{}#{}", file.path, d.qual),
            Lang::Php => d.qual.clone(),
        };
        let empties_class = file.lang == Lang::Py
            && d.parent.is_some_and(|p| dead_members.get(&p).copied().unwrap_or(0) >= idx.decls[p].body_len);
        let removal = if d.shared {
            "none: shares its statement with other declarations"
        } else if empties_class {
            "none: would leave an empty class body"
        } else {
            "declaration"
        };
        let details = json!({
            "removal": removal,
            "export_keyword_span": d.export_kw.map(|(s, e)| vec![s, e]),
            "overrides": overridden(idx, &fqn, d),
            "lines": d.end_line + 1 - d.line,
            "end_line": d.end_line,
            "start_byte": d.start_byte,
            "end_byte": d.end_byte,
            "parse_errors": file.parse_errors,
        });
        let candidate = |kind: &str, reason: &str| {
            json!({
                "language": file.lang,
                "kind": kind,
                "symbol": symbol,
                "file": file.path,
                "line": d.line,
                "reason": reason,
                "details": details,
            })
        };
        let exported_ts = file.lang == Lang::Ts && d.exported && d.parent.is_none();
        let export_kind = if matches!(d.kind, DeclKind::Type | DeclKind::Interface) { "type" } else { "export" };
        if !reach.live_decl[id] {
            if d.parent.is_some_and(|p| !reach.live_decl[p]) {
                continue; // inside a dead class: the class is the candidate
            }
            // Python and PHP module-level variables are read in ways we don't track yet.
            if d.kind == DeclKind::Variable && file.lang != Lang::Ts {
                continue;
            }
            let (kind, reason) = if exported_ts {
                (export_kind, "exported, but no reachable code imports or uses it")
            } else if let Some(p) = d.parent
                && file.lang == Lang::Php
            {
                let explained: Vec<&str> = typed
                    .get(d.name.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|(_, t)| t.as_ref().is_some_and(|t| !t.contains(&p)))
                    .map(|(at, _)| at.as_str())
                    .take(200)
                    .collect();
                if explained.is_empty() {
                    (kind_name(d, file.lang), "nothing reachable uses this member by name")
                } else {
                    let mut c = candidate(
                        kind_name(d, file.lang),
                        "members of this name are only used on other classes (receiver types are certain there)",
                    );
                    c["details"]["explained_refs"] = json!(explained);
                    out.push(c);
                    continue;
                }
            } else if d.parent.is_some() {
                (kind_name(d, file.lang), "nothing reachable uses this member by name")
            } else {
                (kind_name(d, file.lang), "no reachable code uses it")
            };
            out.push(candidate(kind, reason));
        } else if exported_ts && !reach.ext_used[id] && !reach.public_file[d.file] && !d.default_export {
            let mut c = candidate(export_kind, "exported, but only used inside its own file (the `export` is unused)");
            c["details"]["removal"] =
                json!(if d.export_kw.is_some() { "export_keyword" } else { "none: not a plain `export` statement" });
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    //! Golden fixtures: small repositories with planted dead code and tricky live
    //! code. The engine must report exactly the dead code, nothing else.

    use std::path::Path;

    fn candidates(fixture: &str) -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/engine").join(fixture);
        let out = super::analyse(&root.canonicalize().unwrap(), &["ts", "php", "py"]);
        let mut found: Vec<(String, String)> = out["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["kind"].as_str().unwrap().to_string(), c["symbol"].as_str().unwrap().to_string()))
            .collect();
        found.sort();
        found
    }

    fn expect(fixture: &str, expected: &[(&str, &str)]) {
        let mut want: Vec<(String, String)> = expected.iter().map(|(k, s)| (k.to_string(), s.to_string())).collect();
        want.sort();
        assert_eq!(candidates(fixture), want);
    }

    #[test]
    fn typescript_and_vue() {
        expect(
            "ts",
            &[
                // never reached, including a cycle that only reaches itself
                ("file", "src/components/Unused.vue"),
                ("file", "src/lib/cycleA.ts"),
                ("file", "src/lib/cycleB.ts"),
                // exported, never imported (through `export *` too)
                ("export", "src/lib/format.ts#formatDate"),
                ("export", "src/lib/format.ts#joined"),
                ("export", "src/lib/text.ts#Greeter"),
                ("type", "src/lib/types.ts#Unused"),
                // used, but only inside its own file: the `export` is dead
                ("export", "src/lib/format.ts#SEPARATOR"),
                // packages: never imported, or only by dead code (dayjs, from the dead cycle)
                ("dependency", "dayjs"),
                ("dependency", "lodash"),
                ("dev_dependency", "left-pad"),
            ],
        );
        // Used without an import: typescript and sass (the project has .ts and .scss), eslint and
        // jest (scripts), eslint-plugin-vue ("plugin:vue/..."), jest-environment-jsdom ("jsdom"),
        // bootstrap (a stylesheet @use), prettier-plugin-* (autoloaded) and prettier (its host).
        // @types/* go with what they type, so they're never reported alone.
        // Alive: template components and calls, `@/` paths, `export *` and `export {x as y} from`,
        // import.meta.glob, test-only imports, `import type`, the vite config's default export.
    }

    #[test]
    fn php_and_laravel() {
        expect(
            "php",
            &[
                ("file", "app/Http/Controllers/LegacyController.php"),
                ("method", "App\\Http\\Middleware\\Trim::unusedHelper"),
                ("method", "App\\Reports\\Mailer::archive"),
                ("method", "App\\Services\\Billing::refund"),
                ("method", "App\\Services\\Billing::unusedPrivate"),
                ("method", "App\\Support\\Presenter::other"),
                ("dependency", "acme/unused-lib"),
            ],
        );
        // Used: guzzle (a class), acme/discovered (Laravel auto-discovery), the S3 flysystem adapter
        // (the `s3` driver in config/), phpunit (phpunit.xml). php and ext-* aren't packages.
        // Alive: 'UserController@index' routes, every method of framework-rooted classes,
        // middleware `handle`, trait methods of a model, `self::RATE`, classes used from Blade,
        // and `Auth\*Controller`s routed only by `Auth::routes()`.
        // Typed accesses (E5): `$this->archive()` in Reports doesn't keep Mailer::archive alive,
        // but typed properties and parameters reach overrides and implementations, and closures,
        // reassigned variables and names `__call` may forward stay name-based.
        // A plugin extending a platform class that only tests stub (tests/stubs) keeps its hooks.
        // Commented-out references don't count.
    }

    #[test]
    fn python() {
        expect(
            "py",
            &[
                ("file", "src/shop/orphan.py"),
                ("function", "src/shop/pricing.py#discount"),
                ("method", "src/shop/pricing.py#Cart.unused"),
                ("function", "src/shop/tasks.py#never_sent"),
                ("function", "src/shop/web.py#helper_unused"),
                ("dependency", "requests"),
                ("dependency", "pyyaml"),
                ("dev_dependency", "black"),
            ],
        );
        // Used: fastapi and django (imports), pytest (tests and [tool.pytest]), pytest-cov (a plugin),
        // ruff ([tool.ruff]). pyyaml is imported only by the dead orphan module.
        // Alive: pyproject scripts, `from pkg import submodule`, dotted-path strings,
        // decorator-registered routes, dunder methods, properties read as attributes,
        // methods of classes with an external base, test-only callers.
    }

    #[test]
    fn packages_only_dead_code_uses_are_flagged() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/engine");
        for (fixture, package) in [("ts", "dayjs"), ("py", "pyyaml")] {
            let out = super::analyse(&root.join(fixture).canonicalize().unwrap(), &["ts", "php", "py"]);
            let c = out["candidates"].as_array().unwrap().iter().find(|c| c["symbol"] == package).unwrap().clone();
            assert_eq!(c["details"]["only_dead_code"], true, "{package}");
            assert!(c["line"].as_u64().is_some(), "{package} has a manifest line");
        }
    }

    #[test]
    fn globs_translate_to_regexes() {
        let re = regex::Regex::new(&crate::walk::glob_to_regex("src/locales/*.{ts,js}")).unwrap();
        assert!(re.is_match("src/locales/en.ts") && re.is_match("src/locales/el.js"));
        assert!(!re.is_match("src/locales/nested/en.ts"));
        let deep = regex::Regex::new(&crate::walk::glob_to_regex("src/**/*.vue")).unwrap();
        assert!(deep.is_match("src/a/b/C.vue") && deep.is_match("src/C.vue"));
    }

    #[test]
    fn paths_normalize() {
        assert_eq!(crate::walk::normalize("a/b/../c/./d"), "a/c/d");
        assert_eq!(crate::walk::join("src/lib", "../main.ts"), "src/main.ts");
    }
}
