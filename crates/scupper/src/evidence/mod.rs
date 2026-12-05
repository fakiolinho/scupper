//! Evidence: what Scupper checks about each candidate beyond the engine's word.
//!
//! Deterministic and read-only. It runs as one journaled tool of the scan, so
//! the evidence behind every tier replays exactly.

pub mod textsearch;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::candidate::Candidate;
use crate::config::Config;
use textsearch::{TextIndex, blade_variable, pattern_for};

// ---------------------------------------------------------------- git history

/// How old a line or file is, and who last touched it.
#[derive(Clone, Debug, Default)]
pub struct Age {
    pub last_changed: Option<i64>,
    pub author: Option<String>,
    pub uncommitted: bool,
}

impl Age {
    pub fn days(&self, now: i64) -> Option<i64> {
        if self.uncommitted {
            return Some(0);
        }
        self.last_changed.map(|t| (now - t) / 86_400)
    }

    pub fn to_json(&self, now: i64) -> Value {
        json!({
            "last_changed": self.last_changed,
            "age_days": self.days(now),
            "author": self.author,
            "uncommitted": self.uncommitted,
        })
    }
}

pub struct GitHistory {
    root: std::path::PathBuf,
    pub available: bool,
    dirty: HashSet<String>,
    cache: HashMap<String, Age>,
}

impl GitHistory {
    pub fn new(root: &Path) -> GitHistory {
        let mut h =
            GitHistory { root: root.to_path_buf(), available: false, dirty: HashSet::new(), cache: HashMap::new() };
        h.available = h.git(&["rev-parse", "--is-inside-work-tree"]).is_some_and(|o| o.trim() == "true");
        if h.available
            && let Some(status) = h.git(&["status", "--porcelain", "--untracked-files=all"])
        {
            // Not trimmed: porcelain lines start with a significant space.
            for line in status.lines().filter(|l| l.len() > 3) {
                let path = line[3..].rsplit(" -> ").next().unwrap_or("").trim_matches('"');
                h.dirty.insert(path.to_string());
            }
        }
        h
    }

    fn git(&self, args: &[&str]) -> Option<String> {
        let out = Command::new("git").args(args).current_dir(&self.root).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
    }

    pub fn of_file(&mut self, rel: &str) -> Age {
        if let Some(a) = self.cache.get(rel) {
            return a.clone();
        }
        let age = if !self.available {
            Age::default()
        } else if self.dirty.contains(rel) {
            Age { uncommitted: true, ..Age::default() }
        } else {
            match self.git(&["log", "-1", "--format=%ct%x09%an", "--", rel]) {
                Some(out) if !out.trim().is_empty() => {
                    let (ts, author) = out.trim().split_once('\t').unwrap_or((out.trim(), ""));
                    Age {
                        last_changed: ts.parse().ok(),
                        author: (!author.is_empty()).then(|| author.to_string()),
                        uncommitted: false,
                    }
                }
                _ => Age { uncommitted: true, ..Age::default() },
            }
        };
        self.cache.insert(rel.to_string(), age.clone());
        age
    }

    /// When the declaration line last changed (git blame), falling back to the file.
    pub fn of_line(&mut self, rel: &str, line: usize) -> Age {
        if !self.available || self.dirty.contains(rel) {
            return self.of_file(rel);
        }
        let range = format!("{line},{line}");
        let Some(out) = self.git(&["blame", "--porcelain", "-L", &range, "--", rel]) else { return self.of_file(rel) };
        let mut ts = None;
        let mut author = None;
        for row in out.lines() {
            if let Some(t) = row.strip_prefix("committer-time ") {
                ts = t.parse().ok();
            } else if let Some(a) = row.strip_prefix("author ") {
                author = Some(a.to_string());
            }
        }
        match ts {
            Some(t) => Age { last_changed: Some(t), author, uncommitted: false },
            None => self.of_file(rel),
        }
    }
}

// ---------------------------------------------------------------- Laravel routes

const RESOURCE_METHODS: &[&str] = &["__construct", "index", "create", "store", "show", "edit", "update", "destroy"];
const CLASS: &str = r"\\?((?:\w+\\)*\w+)";

static ROUTE_RES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let q = r#"['"]"#;
    vec![
        (Regex::new(&format!(r"{q}{CLASS}@(\w+){q}")).unwrap(), "action"),
        (Regex::new(&format!(r"\[\s*{CLASS}::class\s*,\s*{q}(\w+){q}\s*\]")).unwrap(), "action"),
        (
            Regex::new(&format!(
                r#"(?:resource|apiResource|resources|apiResources)\s*\(\s*{q}[^'"]*{q}\s*,\s*(?:{q}{CLASS}{q}|{CLASS}::class)"#
            ))
            .unwrap(),
            "resource",
        ),
        (Regex::new(&format!(r#"controller\s*\(\s*(?:{q}{CLASS}{q}|{CLASS}::class)\s*\)"#)).unwrap(), "group"),
        (Regex::new(&format!(r#"Route::\w+\s*\(\s*{q}[^'"]*{q}\s*,\s*{CLASS}::class\s*\)"#)).unwrap(), "invoke"),
    ]
});

fn short(name: &str) -> String {
    name.rsplit('\\').next().unwrap_or(name).to_string()
}

/// (short class name, method or "*") -> where routes use it, like `routes/api.php:79`.
/// Matched by short name: route groups add namespaces at runtime.
pub fn route_usages(root: &Path) -> HashMap<(String, String), Vec<String>> {
    let mut used: HashMap<(String, String), Vec<String>> = HashMap::new();
    let dir = root.join("routes");
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "php") {
                files.push(p);
            }
        }
    }
    files.sort();
    for path in files {
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for (n, line) in text.lines().enumerate() {
            let at = format!("{rel}:{}", n + 1);
            for (re, kind) in ROUTE_RES.iter() {
                for c in re.captures_iter(line) {
                    let cls = short(c.get(1).or_else(|| c.get(2)).map(|m| m.as_str()).unwrap_or(""));
                    match *kind {
                        "action" => used.entry((cls, c[2].to_string())).or_default().push(at.clone()),
                        "resource" => {
                            for m in RESOURCE_METHODS {
                                used.entry((cls.clone(), m.to_string())).or_default().push(at.clone());
                            }
                        }
                        "group" => used.entry((cls, "*".into())).or_default().push(at.clone()),
                        _ => used.entry((cls, "__invoke".into())).or_default().push(at.clone()),
                    }
                }
            }
        }
    }
    used
}

pub fn routed(symbol: &str, usages: &HashMap<(String, String), Vec<String>>) -> Vec<String> {
    let Some((cls, method)) = symbol.rsplit_once("::") else { return Vec::new() };
    let s = short(cls);
    let mut out = usages.get(&(s.clone(), method.to_string())).cloned().unwrap_or_default();
    out.extend(usages.get(&(s, "*".into())).cloned().unwrap_or_default());
    out
}

// ---------------------------------------------------------------- vendor

static VENDOR_USE: LazyLock<regex::bytes::Regex> =
    LazyLock::new(|| regex::bytes::Regex::new(r#"(->|::\$|::|['"])\s*([A-Za-z_]\w*)(\s*\(|['"])?"#).unwrap());

/// `{name: kind}` -> where installed packages use each member by name (framework hooks, package options).
/// One byte-regex pass over `vendor/`, whatever the number of names.
pub fn vendor_references(root: &Path, members: &HashMap<String, String>) -> HashMap<String, Vec<String>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let vendor = root.join("vendor");
    if members.is_empty() || !vendor.is_dir() {
        return found;
    }
    let mut stack = vec![vendor];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| x != "php") {
                continue;
            }
            let Ok(data) = std::fs::read(&p) else { continue };
            for c in VENDOR_USE.captures_iter(&data) {
                let name = String::from_utf8_lossy(&c[2]).to_string();
                let Some(kind) = members.get(&name) else { continue };
                if found.get(&name).is_some_and(|v| v.len() >= 3) {
                    continue;
                }
                let prefix = &c[1];
                let suffix = c.get(3).map(|m| m.as_bytes().trim_ascii());
                let quoted = prefix == b"'" || prefix == b"\"";
                let ok = if quoted {
                    suffix.is_some_and(|s| s == b"'" || s == b"\"")
                } else {
                    match kind.as_str() {
                        "method" => suffix == Some(b"("),
                        "property" => prefix == b"::$" || (prefix == b"->" && suffix != Some(b"(")),
                        _ => prefix == b"::",
                    }
                };
                if ok {
                    let line = data[..c.get(0).unwrap().start()].iter().filter(|&&b| b == b'\n').count() + 1;
                    let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy();
                    found.entry(name).or_default().push(format!("{rel}:{line}"));
                }
            }
        }
    }
    found
}

// ---------------------------------------------------------------- gather

static RELATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"return\s+\$this->(?:belongsTo|hasMany|hasOne|belongsToMany|morphTo|morphMany|morphOne|morphToMany|morphedByMany|hasManyThrough|hasOneThrough)\s*\(").unwrap()
});

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Evidence per candidate id.
pub fn gather(root: &Path, candidates: &[Candidate], config: &Config, laravel_app: bool) -> Map<String, Value> {
    crate::progress::start("Indexing files for text search");
    let index = TextIndex::new(root);
    let mut history = GitHistory::new(root);
    let routes = if laravel_app { route_usages(root) } else { HashMap::new() };
    let now = now();
    let php_members: HashMap<String, String> = candidates
        .iter()
        .filter(|c| c.language == "php" && c.symbol.contains("::"))
        .map(|c| (c.symbol.rsplit("::").next().unwrap_or("").trim_start_matches('$').to_string(), c.kind.clone()))
        .collect();
    if root.join("vendor").is_dir() && !php_members.is_empty() {
        crate::progress::start("Reading installed packages (vendor/)");
    }
    let from_vendor = vendor_references(root, &php_members);
    // References from code that is itself dead don't keep anything alive (SCARF's rule).
    let dead_files: HashSet<String> = candidates.iter().filter(|c| c.kind == "file").map(|c| c.file.clone()).collect();

    let mut out = Map::new();
    crate::progress::start("Checking evidence");
    for (i, c) in candidates.iter().enumerate() {
        crate::progress::set(i, candidates.len());
        let mut ev = Map::new();
        let line = c.line.map(|l| l as usize);
        if let Some(k) = config.kept_by(&c.symbol, &c.file) {
            ev.insert("keep".into(), json!(format!("scupper.toml keep pattern `{k}`")));
        } else if let Some(l) = line
            && index.comment_above(&c.file, l).iter().any(|s| s.contains(&config.keep_marker))
        {
            ev.insert("keep".into(), json!(format!("`{}` comment", config.keep_marker)));
        }

        let declares: Vec<String> = c
            .details
            .get("declares")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if let Some(pattern) = pattern_for(&c.kind, &c.language, &c.symbol, &c.file, &declares) {
            // References from the candidate's own file don't count: the engine already analysed those.
            let mut exclude = dead_files.clone();
            exclude.insert(c.file.clone());
            // Typed accesses the engine resolved to other classes aren't references to this one.
            let explained: HashSet<String> = c
                .details
                .get("explained_refs")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let (mut hits, mut total) = index.search_ignoring(&pattern, &exclude, &explained, None, 5);
            if c.language == "php" && c.kind == "property" {
                // Public properties of mailables, notifications and components become `$name` in Blade views.
                let name = c.symbol.rsplit("::").next().unwrap_or("").trim_start_matches('$');
                let (more, n) =
                    index.search(&blade_variable(name), &exclude, Some(".blade.php"), 5 - hits.len().min(5));
                hits.extend(more);
                total += n;
            }
            ev.insert("text_refs".into(), Value::Array(hits.iter().map(|h| h.to_json()).collect()));
            ev.insert("text_ref_count".into(), json!(total));
        }

        let member = c.symbol.rsplit("::").next().unwrap_or("").trim_start_matches('$');
        if c.language == "php"
            && c.symbol.contains("::")
            && let Some(refs) = from_vendor.get(member)
        {
            ev.insert("vendor_refs".into(), json!(refs));
        }

        if c.language == "php" && c.kind == "method" {
            let r = routed(&c.symbol, &routes);
            if !r.is_empty() {
                ev.insert("routes".into(), json!(r.into_iter().take(5).collect::<Vec<_>>()));
            }
            let cls = c.symbol.rsplit_once("::").map(|(k, _)| short(k)).unwrap_or_default();
            let interface = index.text_of(&c.file).is_some_and(|t| {
                Regex::new(&format!(r"\binterface\s+{}\b", regex::escape(&cls))).is_ok_and(|r| r.is_match(t))
            });
            ev.insert("in_interface".into(), json!(interface));
            if let Some(l) = line
                && laravel_app
                && RELATION.is_match(&index.lines_after(&c.file, l, 8).join("\n"))
            {
                ev.insert("eloquent_relation".into(), json!(true));
            }
        }

        let age = match line {
            Some(l) if c.kind != "file" => history.of_line(&c.file, l),
            _ => history.of_file(&c.file),
        };
        let mut age_json = age.to_json(now);
        if !history.available {
            age_json["no_git"] = json!(true);
        }
        ev.insert("age".into(), age_json);
        out.insert(c.id(), Value::Object(ev));
    }
    crate::progress::set(candidates.len(), candidates.len());
    crate::progress::finish();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (rel, text) in files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    fn git(root: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "Ann")
            .env("GIT_AUTHOR_EMAIL", "a@x")
            .env("GIT_COMMITTER_NAME", "Ann")
            .env("GIT_COMMITTER_EMAIL", "a@x")
            .env("GIT_AUTHOR_DATE", "2024-01-01T00:00:00")
            .env("GIT_COMMITTER_DATE", "2024-01-01T00:00:00")
            .output()
            .unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    }

    fn commit_all(root: &Path) {
        git(root, &["init", "-q"]);
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "init"]);
    }

    fn cand(language: &str, kind: &str, symbol: &str, file: &str, line: Option<u64>) -> Candidate {
        Candidate {
            language: language.into(),
            kind: kind.into(),
            symbol: symbol.into(),
            file: file.into(),
            line,
            detector: "scupper".into(),
            reason: "r".into(),
            details: Map::new(),
        }
    }

    #[test]
    fn text_search_ignores_the_own_file_docs_and_lockfiles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            &[
                ("src/greet.ts", "export function farewell() {}\nfarewell();\n"),
                ("README.md", "call farewell() to say bye"),
                ("package-lock.json", "{\"farewell\": 1}"),
                ("src/other.ts", "const farewellMessage = 1;\n"),
            ],
        );
        let pattern = pattern_for("export", "ts", "src/greet.ts#farewell", "src/greet.ts", &[]).unwrap();
        let exclude: HashSet<String> = ["src/greet.ts".to_string()].into();
        assert_eq!(TextIndex::new(root).search(&pattern, &exclude, None, 5).1, 0); // farewellMessage isn't a hit
        write(root, &[("src/uses.vue", "<script>import { farewell } from './greet'</script>")]);
        let (hits, n) = TextIndex::new(root).search(&pattern, &exclude, None, 5);
        assert_eq!((n, hits[0].file.as_str(), hits[0].line), (1, "src/uses.vue", 1));
    }

    #[test]
    fn file_needles_cover_index_files_and_sass_partials() {
        assert_eq!(
            textsearch::file_needles("app/components/Breadcrumb/index.vue"),
            ["Breadcrumb/index", "Breadcrumb", "index.vue"]
        );
        assert_eq!(textsearch::file_needles("app/assets/scss/amp/_vars.scss"), ["vars", "amp/vars", "_vars.scss"]);
    }

    #[test]
    fn php_patterns_look_for_calls_and_strings_not_bare_words() {
        let p = pattern_for("method", "php", "App\\Foo::refund", "app/Foo.php", &[]).unwrap();
        let found = |t: &str| p.alts.iter().any(|a| a.matches_any(t));
        assert!(found("$billing->refund($x)") && found("[Foo::class, 'refund']") && found("'Foo@refund'"));
        assert!(!found("// refund policy") && !found("$refundTotal"));
    }

    #[test]
    fn php_class_files_are_searched_by_fqn_and_code_position() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (
                    "app/Http/Requests/Questions/Update.php",
                    "<?php namespace App\\Http\\Requests\\Questions; class Update {}",
                ),
                ("app/Console/Sync.php", "<?php // Update the purchases in bulk\n"),
                ("app/Http/Controllers/Q.php", "<?php use App\\Http\\Requests\\Questions\\Update as UpdateRequest;"),
            ],
        );
        let p = pattern_for(
            "file",
            "php",
            "x",
            "app/Http/Requests/Questions/Update.php",
            &["App\\Http\\Requests\\Questions\\Update".into()],
        )
        .unwrap();
        let exclude: HashSet<String> = ["app/Http/Requests/Questions/Update.php".to_string()].into();
        let (hits, _) = TextIndex::new(dir.path()).search(&p, &exclude, None, 5);
        assert!(!hits.is_empty() && hits.iter().all(|h| h.file == "app/Http/Controllers/Q.php"));
    }

    #[test]
    fn python_patterns() {
        let p = pattern_for("method", "py", "src/shop/pricing.py#Cart.unused", "src/shop/pricing.py", &[]).unwrap();
        let found = |t: &str| p.alts.iter().any(|a| a.matches_any(t));
        assert!(found("cart.unused()") && found("getattr(cart, \"unused\")") && !found("unused_total"));
        let f = pattern_for("file", "py", "src/shop/tasks.py", "src/shop/tasks.py", &[]).unwrap();
        let found = |t: &str| f.alts.iter().any(|a| a.matches_any(t));
        assert!(found("CELERY = [\"shop.tasks\"]") && !found("subtasks = 1"));
    }

    #[test]
    fn route_usages_resolve_every_route_style() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[(
                "routes/api.php",
                "<?php\nRoute::group(['namespace' => 'API'], function () {\n    Route::get('brands', 'BrandsController@index');\n    Route::apiResource('orders', 'OrdersController', ['except' => ['update']]);\n    Route::post('pay', [App\\Http\\Controllers\\PayController::class, 'store']);\n    Route::controller(ReportController::class)->group(function () {});\n    Route::get('hook', WebhookController::class);\n});\n",
            )],
        );
        let used = route_usages(dir.path());
        assert_eq!(routed("App\\Http\\Controllers\\API\\BrandsController::index", &used), ["routes/api.php:3"]);
        assert!(!routed("App\\Http\\Controllers\\Admin\\BrandsController::index", &used).is_empty());
        assert!(!routed("App\\X\\OrdersController::destroy", &used).is_empty());
        assert!(!routed("App\\X\\PayController::store", &used).is_empty());
        assert!(!routed("App\\X\\ReportController::anything", &used).is_empty());
        assert!(!routed("App\\X\\WebhookController::__invoke", &used).is_empty());
        assert!(routed("App\\X\\BrandsController::show", &used).is_empty());
    }

    #[test]
    fn vendor_references_find_members_a_package_reads_by_name() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                ("vendor/acme/revisions/src/Revisionable.php", "<?php if (isset($this->revisionEnabled)) {}"),
                ("vendor/acme/other/src/X.php", "<?php function unrelated() {}"),
            ],
        );
        let members: HashMap<String, String> =
            [("revisionEnabled".into(), "property".into()), ("calculateStats".into(), "method".into())].into();
        let found = vendor_references(dir.path(), &members);
        assert_eq!(found.len(), 1);
        assert_eq!(found["revisionEnabled"], ["vendor/acme/revisions/src/Revisionable.php:1"]);
    }

    #[test]
    fn git_history_ages_lines_and_flags_uncommitted_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &[("a.php", "<?php\nold();\n"), ("b.php", "<?php\n")]);
        commit_all(root);
        write(root, &[("b.php", "<?php\nchanged();\n")]);
        let mut h = GitHistory::new(root);
        let a = h.of_line("a.php", 2);
        assert_eq!(a.author.as_deref(), Some("Ann"));
        assert!(a.days(now()).unwrap() > 300);
        assert!(h.of_file("b.php").uncommitted);
        let plain = tempfile::tempdir().unwrap();
        assert!(!GitHistory::new(plain.path()).available);
    }

    #[test]
    fn gather_keeps_routed_and_marked_code_and_ignores_dead_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            &[
                (
                    "app/Http/Controllers/BrandsController.php",
                    "<?php\nclass BrandsController {\n  public function index() {}\n  // @scupper-keep\n  public function legacy() {}\n  public function unused() {}\n}\n",
                ),
                ("routes/api.php", "<?php Route::get('b', 'BrandsController@index');"),
                ("app/A/LoginController.php", "<?php namespace App\\A; class LoginController extends Controller {}"),
                ("app/B/LoginController.php", "<?php namespace App\\B; class LoginController extends Controller {}"),
            ],
        );
        commit_all(root);
        let sym = "App\\Http\\Controllers\\BrandsController::";
        let f = "app/Http/Controllers/BrandsController.php";
        let mut cands = vec![
            cand("php", "method", &format!("{sym}index"), f, Some(3)),
            cand("php", "method", &format!("{sym}legacy"), f, Some(5)),
            cand("php", "method", &format!("{sym}unused"), f, Some(6)),
        ];
        for (x, path) in [("A", "app/A/LoginController.php"), ("B", "app/B/LoginController.php")] {
            let mut c = cand("php", "file", path, path, None);
            c.details.insert("declares".into(), serde_json::json!([format!("App\\{x}\\LoginController")]));
            cands.push(c);
        }
        let ev = gather(root, &cands, &Config::default(), true);
        let tier = |c: &Candidate| crate::tiers::assess(c, ev[&c.id()].as_object().unwrap(), &Config::default()).tier;
        assert_eq!(tier(&cands[0]), "C"); // routed
        assert_eq!(tier(&cands[1]), "C"); // @scupper-keep
        assert_eq!(tier(&cands[2]), "B"); // unrouted controller action: ask
        // Two dead files naming each other don't keep each other alive.
        assert_eq!(tier(&cands[3]), "A");
        assert_eq!(tier(&cands[4]), "A");
        assert_eq!(ev[&cands[2].id()]["age"]["author"], "Ann");
    }
}
