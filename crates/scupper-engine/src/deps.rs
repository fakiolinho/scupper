//! Unused dependencies: npm (package.json), Composer (composer.json) and Python
//! (pyproject.toml, requirements*.txt).
//!
//! A package is used if live code imports it (reachability decides "live"),
//! or if something outside the code uses it: a script binary, a config file,
//! CI, framework auto-discovery, a peer of a used package, a stylesheet import.
//! Installed packages (`node_modules`, `vendor/`, a virtualenv) make the
//! mapping exact; without them, conventions are used.
//!
//! A package only dead code imports is still reported, with `only_dead_code`:
//! it goes when that code goes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use regex::Regex;
use serde_json::{Value, json};

use crate::model::*;
use crate::reach::Reach;
use crate::walk::{self, Files};

/// Text of files where tools, CI and scripts name packages and binaries.
struct ConfigText {
    text: String,
}

impl ConfigText {
    fn load(root: &Path, files: &Files, extra_exclude: &[&str]) -> Self {
        let name_re = crate::re!(
            r"(?x)(^|/)(
                [^/]*\.(json|ya?ml|toml|cfg|ini|neon|xml|xml\.dist|sh|mk|env\.example)
              | \.[\w.-]*rc(\.[cm]?[jt]s)?
              | [\w.-]+\.config\.[cm]?[jt]s
              | webpack\.mix\.js | [Gg]ulpfile\.[cm]?js | Gruntfile\.[cm]?js
              | Makefile | Dockerfile[\w.-]* | Procfile | Justfile | Taskfile[\w.]*
              | \.github/workflows/[^/]+ | \.gitlab-ci\.yml | \.circleci/[^/]+ | bitbucket-pipelines\.yml
              | artisan | manage\.py | noxfile\.py | tox\.ini
            )$"
        );
        let mut text = String::new();
        for p in &files.paths {
            if !name_re.is_match(p) || extra_exclude.contains(&p.as_str()) || p.contains("lock") {
                continue;
            }
            if let Some(t) = walk::read(root, p) {
                text.push_str(&t);
                text.push('\n');
            }
        }
        ConfigText { text }
    }

    /// Does any config text name `word` (as a whole word or path segment)?
    fn names(&self, word: &str) -> bool {
        if word.is_empty() || !self.text.contains(word) {
            return false;
        }
        let re = Regex::new(&format!(r"(?:^|[^\w@./-]){}(?:$|[^\w-])", regex::escape(word)));
        re.is_ok_and(|r| r.is_match(&self.text))
    }
}

fn line_of(text: &str, needle: &str) -> Option<usize> {
    text.lines().position(|l| l.contains(needle)).map(|i| i + 1)
}

fn candidate(
    lang: Lang,
    kind: &str,
    name: &str,
    file: &str,
    line: Option<usize>,
    reason: &str,
    details: Value,
) -> Value {
    json!({
        "language": lang,
        "kind": kind,
        "symbol": name,
        "file": file,
        "line": line,
        "reason": reason,
        "details": details,
    })
}

/// Packages any code imports, alive or dead.
fn any_packages(idx: &Index, lang: Lang) -> HashSet<String> {
    let mut out = HashSet::new();
    for f in idx.files.iter().filter(|f| f.lang == lang) {
        for u in &f.uses {
            match &u.kind {
                UseKind::Package(p) => {
                    out.insert(p.clone());
                }
                UseKind::Dotted(d) => {
                    out.insert(d.split('.').next().unwrap_or("").to_string());
                }
                _ => {}
            }
        }
    }
    out
}

pub fn analyse(root: &Path, idx: &Index, reach: &Reach, files: &Files) -> (Vec<Value>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    npm(root, idx, reach, files, &mut out);
    composer(root, idx, reach, files, &mut out, &mut warnings);
    python(root, idx, reach, files, &mut out);
    (out, warnings)
}

// ---------------------------------------------------------------- npm

/// Binaries whose package name differs from the binary.
const NPM_BINS: &[(&str, &str)] = &[
    ("vue-cli-service", "@vue/cli-service"),
    ("tsc", "typescript"),
    ("tsserver", "typescript"),
    ("nuxi", "nuxi"),
    ("ng", "@angular/cli"),
    ("babel", "@babel/cli"),
    ("playwright", "@playwright/test"),
    ("webpack-dev-server", "webpack-dev-server"),
    ("mix", "laravel-mix"),
    ("svelte-kit", "@sveltejs/kit"),
    ("changeset", "@changesets/cli"),
    ("vue-tsc", "vue-tsc"),
    ("eslint_d", "eslint_d"),
    ("sb", "storybook"),
    ("storybook", "@storybook/cli"),
    ("cypress", "cypress"),
    ("nuxt-ts", "@nuxt/typescript-runtime"),
    ("nuxt-ts-build", "@nuxt/typescript-build"),
];

/// Packages a build uses without any import, when the project has what they handle.
fn npm_implicit(root: &Path, files: &Files, deps: &HashSet<String>) -> Vec<(String, &'static str)> {
    let has = |ext: &[&str]| files.paths.iter().any(|p| ext.iter().any(|e| p.ends_with(e)));
    let vue_lang = |lang: &str| {
        files.paths.iter().filter(|p| p.ends_with(".vue")).take(400).any(|p| {
            walk::read(root, p)
                .is_some_and(|t| t.contains(&format!("lang=\"{lang}\"")) || t.contains(&format!("lang='{lang}'")))
        })
    };
    let mut out: Vec<(String, &str)> = Vec::new();
    let mut add = |names: &[&str], why: &'static str| {
        for n in names {
            if deps.contains(*n) {
                out.push((n.to_string(), why));
            }
        }
    };
    if has(&[".ts", ".tsx", ".mts", ".cts"]) || vue_lang("ts") {
        add(&["typescript", "tslib", "ts-node", "tsx"], "the project has TypeScript files");
    }
    if has(&[".scss", ".sass"]) || vue_lang("scss") || vue_lang("sass") {
        add(&["sass", "node-sass", "sass-embedded", "sass-loader", "fibers"], "the project has Sass styles");
    }
    if has(&[".less"]) || vue_lang("less") {
        add(&["less", "less-loader"], "the project has Less styles");
    }
    if has(&[".styl"]) || vue_lang("stylus") {
        add(&["stylus", "stylus-loader"], "the project has Stylus styles");
    }
    if has(&[".vue"]) {
        add(
            &[
                "vue-template-compiler",
                "@vue/compiler-sfc",
                "vue-loader",
                "vue-style-loader",
                "vue-jest",
                "@vue/vue3-jest",
                "@vue/vue2-jest",
            ],
            "the project has Vue single-file components",
        );
    }
    if has(&[".svelte"]) {
        add(&["svelte-preprocess", "svelte-check"], "the project has Svelte components");
    }
    if has(&[".css", ".scss", ".vue"]) {
        add(
            &["css-loader", "style-loader", "postcss-loader", "mini-css-extract-plugin"],
            "the build processes stylesheets",
        );
    }
    let bundler =
        ["laravel-mix", "vite", "@vue/cli-service", "nuxt", "next", "autoprefixer", "tailwindcss", "postcss-loader"];
    if bundler.iter().any(|b| deps.contains(*b)) || files.paths.iter().any(|p| p.contains("postcss.config")) {
        add(&["postcss"], "the bundler runs PostCSS (a peer dependency)");
    }
    // Tools that load plugins by naming convention, with no config line.
    for d in deps {
        let short = d.rsplit('/').next().unwrap_or(d);
        let why = if deps.contains("prettier")
            && (short.starts_with("prettier-plugin-") || d.starts_with("@prettier/plugin-"))
        {
            Some("Prettier loads its plugins automatically")
        } else if deps.contains("@vue/cli-service")
            && (d.starts_with("@vue/cli-plugin-") || short.starts_with("vue-cli-plugin-"))
        {
            Some("Vue CLI loads its plugins automatically")
        } else {
            None
        };
        if let Some(why) = why {
            out.push((d.clone(), why));
        }
    }
    out
}

fn npm(root: &Path, idx: &Index, reach: &Reach, files: &Files, out: &mut Vec<Value>) {
    let Some(text) = walk::read(root, "package.json") else { return };
    let Ok(pkg) = serde_json::from_str::<Value>(&text) else { return };
    let mut declared: Vec<(String, &str)> = Vec::new();
    for (section, kind) in [("dependencies", "dependency"), ("devDependencies", "dev_dependency")] {
        if let Some(obj) = pkg.get(section).and_then(|v| v.as_object()) {
            for name in obj.keys() {
                declared.push((name.clone(), kind));
            }
        }
    }
    if declared.is_empty() {
        return;
    }
    let deps: HashSet<String> = declared.iter().map(|(n, _)| n.clone()).collect();
    let mut used: HashMap<String, String> = HashMap::new();
    for (lang, p) in &reach.packages {
        if *lang == Lang::Ts && deps.contains(p) {
            used.entry(p.clone()).or_insert_with(|| "imported by reachable code".into());
        }
    }
    for (n, why) in npm_implicit(root, files, &deps) {
        used.entry(n).or_insert_with(|| why.into());
    }

    // Stylesheets: @import '~bootstrap/scss/...', @use 'pkg', url(~pkg/...).
    let style_re = crate::re!(r#"(?:@(?:import|use|forward)\s+(?:url\()?|url\()\s*['"]?~?((?:@[\w.-]+/)?[\w.-]+)"#);
    for p in files
        .paths
        .iter()
        .filter(|p| [".scss", ".sass", ".less", ".css", ".vue", ".styl"].iter().any(|e| p.ends_with(e)))
    {
        if let Some(t) = walk::read(root, p) {
            for c in style_re.captures_iter(&t) {
                if deps.contains(&c[1]) {
                    used.entry(c[1].to_string()).or_insert_with(|| format!("imported by a stylesheet ({p})"));
                }
            }
        }
    }

    // Binaries run by package.json scripts.
    let installed = walk::exists(root, "node_modules");
    let mut bin_to_pkg: HashMap<String, String> =
        NPM_BINS.iter().map(|(b, p)| (b.to_string(), p.to_string())).collect();
    if installed {
        for name in &deps {
            if let Some(t) = walk::read(root, &format!("node_modules/{name}/package.json"))
                && let Ok(meta) = serde_json::from_str::<Value>(&t)
            {
                match meta.get("bin") {
                    Some(Value::String(_)) => {
                        let short = name.rsplit('/').next().unwrap_or(name).to_string();
                        bin_to_pkg.insert(short, name.clone());
                    }
                    Some(Value::Object(m)) => {
                        for b in m.keys() {
                            bin_to_pkg.insert(b.clone(), name.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let script_text: String = pkg
        .get("scripts")
        .and_then(|v| v.as_object())
        .map(|m| m.values().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let word = crate::re!(r"[@\w][\w@./:-]*");
    for token in word.find_iter(&script_text).map(|m| m.as_str()) {
        let token = token.trim_end_matches(':');
        if let Some(p) = bin_to_pkg.get(token).filter(|p| deps.contains(*p)) {
            used.entry(p.clone()).or_insert_with(|| format!("its `{token}` binary runs in a package.json script"));
        }
        if deps.contains(token) {
            used.entry(token.to_string()).or_insert_with(|| "named in a package.json script".into());
        }
        // Convention: a package's binary is often its own unscoped name.
        for d in &deps {
            if d.rsplit('/').next() == Some(token) {
                used.entry(d.clone()).or_insert_with(|| format!("its `{token}` binary runs in a package.json script"));
            }
        }
    }

    // Config files, CI and the rest of package.json (eslintConfig, jest, browserslist, ...).
    let config = ConfigText::load(root, files, &["package.json"]);
    let mut pkg_rest = pkg.clone();
    if let Some(o) = pkg_rest.as_object_mut() {
        for k in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
            "scripts",
            "name",
            "version",
        ] {
            o.remove(k);
        }
    }
    let pkg_rest = pkg_rest.to_string();
    for d in &deps {
        if used.contains_key(d) {
            continue;
        }
        let mut names = vec![d.clone()];
        // eslint-plugin-x is configured as "x" / "plugin:x/..."; eslint-config-x as "x"; @scope/eslint-plugin as "@scope".
        let short = d.rsplit('/').next().unwrap_or(d);
        for prefix in [
            "jest-environment-",
            "eslint-plugin-",
            "eslint-config-",
            "prettier-plugin-",
            "babel-preset-",
            "babel-plugin-",
            "stylelint-config-",
            "stylelint-",
            "postcss-",
            "remark-",
            "rollup-plugin-",
            "vite-plugin-",
        ] {
            if let Some(rest) = short.strip_prefix(prefix) {
                names.push(rest.to_string());
                if let Some((scope, _)) = d.split_once('/') {
                    names.push(format!("{scope}/{rest}"));
                }
            }
        }
        if short == "eslint-plugin" || short == "eslint-config" {
            if let Some((scope, _)) = d.split_once('/') {
                names.push(scope.to_string());
            }
        }
        for n in names {
            if config.names(&n) || pkg_rest.contains(&format!("\"{n}")) {
                used.insert(d.clone(), "named in a config, CI or tooling file".into());
                break;
            }
        }
    }

    // Hosts: a declared plugin needs its host (prettier-plugin-x -> prettier, eslint-plugin-x -> eslint,
    // jest-environment-x -> jest, @prettier/plugin-php -> prettier).
    for d in &deps {
        let short = d.rsplit('/').next().unwrap_or(d);
        let mut hosts = Vec::new();
        for marker in ["-plugin-", "-config-", "-environment-", "-preset-", "-loader-", "-adapter-"] {
            if let Some((host, _)) = short.split_once(marker) {
                hosts.push(host.to_string());
            }
        }
        if let Some((scope, _)) = d.split_once('/') {
            hosts.push(scope.trim_start_matches('@').to_string());
        }
        for h in hosts {
            if deps.contains(&h) && h != *d {
                used.entry(h.clone()).or_insert_with(|| format!("its plugin `{d}` is declared"));
            }
        }
    }

    // Peers: a used package's peer dependencies are used too (needs node_modules).
    if installed {
        let mut changed = true;
        while changed {
            changed = false;
            let current: Vec<String> = used.keys().cloned().collect();
            for p in current {
                let Some(t) = walk::read(root, &format!("node_modules/{p}/package.json")) else { continue };
                let Ok(meta) = serde_json::from_str::<Value>(&t) else { continue };
                if let Some(peers) = meta.get("peerDependencies").and_then(|v| v.as_object()) {
                    for peer in peers.keys() {
                        if deps.contains(peer) && !used.contains_key(peer) {
                            used.insert(peer.clone(), format!("a peer dependency of `{p}`"));
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    let anywhere = any_packages(idx, Lang::Ts);
    for (name, kind) in declared {
        // @types/x describes x or a global; it goes with x, so it's never reported alone.
        if used.contains_key(&name) || name.starts_with("@types/") {
            continue;
        }
        let only_dead = anywhere.contains(&name);
        let reason = if only_dead {
            "only unreachable code imports it"
        } else {
            "nothing imports it, and no script, config or CI file names it"
        };
        out.push(candidate(
            Lang::Ts,
            kind,
            &name,
            "package.json",
            line_of(&text, &format!("\"{name}\"")),
            reason,
            json!({"ecosystem": "npm", "only_dead_code": only_dead, "installed": installed}),
        ));
    }
}

// ---------------------------------------------------------------- Composer

fn composer(root: &Path, idx: &Index, reach: &Reach, files: &Files, out: &mut Vec<Value>, warnings: &mut Vec<String>) {
    let Some(text) = walk::read(root, "composer.json") else { return };
    let Ok(composer) = serde_json::from_str::<Value>(&text) else { return };
    let mut declared: Vec<(String, &str)> = Vec::new();
    for (section, kind) in [("require", "dependency"), ("require-dev", "dev_dependency")] {
        if let Some(obj) = composer.get(section).and_then(|v| v.as_object()) {
            for name in obj.keys() {
                if name == "php" || name.starts_with("ext-") || name.starts_with("lib-") || !name.contains('/') {
                    continue;
                }
                declared.push((name.clone(), kind));
            }
        }
    }
    if declared.is_empty() {
        return;
    }
    let installed: Value = match walk::read(root, "vendor/composer/installed.json")
        .and_then(|t| serde_json::from_str(&t).ok())
    {
        Some(v) => v,
        None => {
            warnings.push("vendor/composer/installed.json not found: unused Composer packages need `composer install` to be checked".into());
            return;
        }
    };
    let packages: Vec<Value> = match &installed {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.get("packages").and_then(|p| p.as_array()).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    let meta: HashMap<String, Value> = packages
        .into_iter()
        .filter_map(|p| p.get("name").and_then(|n| n.as_str()).map(|n| (n.to_lowercase(), p.clone())))
        .collect();
    let mut config = ConfigText::load(root, files, &["composer.json"]);
    let scripts = composer.get("scripts").map(|s| s.to_string()).unwrap_or_default();
    let laravel = declared.iter().any(|(n, _)| n == "laravel/framework");
    // Laravel picks drivers by name in config/*.php and the environment.
    let mut laravel_config = String::new();
    if laravel {
        for p in files.paths.iter().filter(|p| p.starts_with("config/") && p.ends_with(".php") || p.starts_with(".env"))
        {
            if let Some(t) = walk::read(root, p) {
                laravel_config.push_str(&t.to_lowercase());
                laravel_config.push('\n');
            }
        }
        config.text.push_str(&laravel_config);
    }

    for (name, kind) in declared {
        let Some(m) = meta.get(&name.to_lowercase()) else { continue };
        let mut why: Option<String> = None;
        let namespaces: Vec<String> = ["psr-4", "psr-0"]
            .iter()
            .filter_map(|k| m.pointer(&format!("/autoload/{k}")).and_then(|v| v.as_object()))
            .flat_map(|o| o.keys().map(|k| k.trim_end_matches('\\').to_lowercase()))
            .filter(|k| !k.is_empty())
            .collect();
        if namespaces.iter().any(|ns| reach.php_classes.iter().any(|c| c == ns || c.starts_with(&format!("{ns}\\")))) {
            why = Some("reachable code uses its classes".into());
        } else if m.pointer("/extra/laravel").is_some() && laravel {
            why = Some("Laravel auto-discovers it (extra.laravel)".into());
        } else if m.pointer("/autoload/files").is_some() {
            why = Some("it autoloads global helper functions".into());
        } else if m
            .get("type")
            .and_then(|t| t.as_str())
            .is_some_and(|t| t.starts_with("composer-") || t == "metapackage" || t.ends_with("-plugin"))
        {
            why = Some("it's a Composer plugin or metapackage".into());
        } else if let Some(driver) =
            laravel_driver(&name).filter(|d| laravel && d.iter().any(|w| config_word(&laravel_config, w)))
        {
            why = Some(format!("Laravel uses it for the `{}` driver configured in config/", driver[0]));
        } else if name == "doctrine/dbal" && laravel && migrations_change_columns(root, files) {
            why = Some("Laravel needs it for `->change()` / `renameColumn` in migrations".into());
        } else if name == "laravel/framework" || (name == "fakerphp/faker" && walk::exists(root, "database/factories"))
        {
            why = Some("the framework uses it".into());
        } else if name == "phpunit/phpunit"
            && (walk::exists(root, "phpunit.xml") || walk::exists(root, "phpunit.xml.dist"))
        {
            why = Some("phpunit.xml configures it".into());
        } else {
            let bins: Vec<String> = m
                .get("bin")
                .and_then(|b| b.as_array())
                .map(|a| {
                    a.iter().filter_map(|s| s.as_str()).map(|s| s.rsplit('/').next().unwrap_or(s).to_string()).collect()
                })
                .unwrap_or_default();
            let short = name.rsplit('/').next().unwrap_or(&name);
            // A short name only counts if it's distinctive: "lang", "http" or "client" are everywhere.
            let short = Some(short).filter(|s| s.len() >= 6 && !GENERIC_SHORT.contains(s));
            for n in bins.iter().map(String::as_str).chain([name.as_str()]).chain(short) {
                if scripts.contains(n) || config.names(n) {
                    why = Some(format!("`{n}` is named in composer scripts, a config or CI file"));
                    break;
                }
            }
        }
        if why.is_some() {
            continue;
        }
        let only_dead = {
            let any = any_php_classes(idx);
            namespaces.iter().any(|ns| any.iter().any(|c| c.starts_with(&format!("{ns}\\"))))
        };
        let reason = if only_dead {
            "only unreachable code uses its classes"
        } else {
            "no code uses its classes, and nothing else names it"
        };
        out.push(candidate(
            Lang::Php,
            kind,
            &name,
            "composer.json",
            line_of(&text, &format!("\"{name}\"")),
            reason,
            json!({"ecosystem": "composer", "only_dead_code": only_dead, "namespaces": namespaces, "installed": true}),
        ));
    }
}

const GENERIC_SHORT: &[&str] = &["client", "framework", "support", "laravel", "common", "plugin", "bundle", "helpers"];

fn migrations_change_columns(root: &Path, files: &Files) -> bool {
    files
        .paths
        .iter()
        .filter(|p| p.starts_with("database/migrations/"))
        .any(|p| walk::read(root, p).is_some_and(|t| t.contains("->change()") || t.contains("renameColumn")))
}

/// Packages Laravel loads when a config file names a driver.
fn laravel_driver(package: &str) -> Option<&'static [&'static str]> {
    Some(match package {
        "league/flysystem-aws-s3-v3" | "aws/aws-sdk-php" => &["s3", "ses", "sqs", "dynamodb"],
        "league/flysystem-sftp" | "league/flysystem-sftp-v3" => &["sftp"],
        "league/flysystem-ftp" => &["ftp"],
        "symfony/mailgun-mailer" => &["mailgun"],
        "symfony/postmark-mailer" | "wildbit/swiftmailer-postmark" => &["postmark"],
        "symfony/http-client" => &["mailgun", "postmark", "resend"],
        "meilisearch/meilisearch-php" | "http-interop/http-factory-guzzle" => &["meilisearch"],
        "algolia/algoliasearch-client-php" => &["algolia"],
        "typesense/typesense-php" => &["typesense"],
        "pusher/pusher-php-server" => &["pusher"],
        "predis/predis" => &["predis"],
        "pda/pheanstalk" => &["beanstalkd"],
        "guzzlehttp/guzzle" => &["http", "guzzle"],
        _ => return None,
    })
}

fn config_word(text: &str, word: &str) -> bool {
    Regex::new(&format!(r#"['"=]\s*{}\b"#, regex::escape(word))).is_ok_and(|r| r.is_match(text))
}

fn any_php_classes(idx: &Index) -> HashSet<String> {
    idx.files
        .iter()
        .filter(|f| f.lang == Lang::Php)
        .flat_map(|f| f.uses.iter())
        .filter_map(|u| match &u.kind {
            UseKind::Class(c) => Some(c.trim_start_matches('\\').to_lowercase()),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- Python

/// Distribution name -> import names, where they differ (and no virtualenv says otherwise).
const PY_IMPORTS: &[(&str, &[&str])] = &[
    ("beautifulsoup4", &["bs4"]),
    ("pillow", &["PIL"]),
    ("pyyaml", &["yaml"]),
    ("python-dateutil", &["dateutil"]),
    ("scikit-learn", &["sklearn"]),
    ("opencv-python", &["cv2"]),
    ("opencv-python-headless", &["cv2"]),
    ("psycopg2-binary", &["psycopg2"]),
    ("psycopg", &["psycopg"]),
    ("python-dotenv", &["dotenv"]),
    ("djangorestframework", &["rest_framework"]),
    ("djangorestframework-simplejwt", &["rest_framework_simplejwt"]),
    ("django-cors-headers", &["corsheaders"]),
    ("django-filter", &["django_filters"]),
    ("django-environ", &["environ"]),
    ("django-storages", &["storages"]),
    ("django-extensions", &["django_extensions"]),
    ("django-debug-toolbar", &["debug_toolbar"]),
    ("attrs", &["attr", "attrs"]),
    ("pyjwt", &["jwt"]),
    ("protobuf", &["google"]),
    ("google-cloud-storage", &["google"]),
    ("typing-extensions", &["typing_extensions"]),
    ("msgpack-python", &["msgpack"]),
    ("pymysql", &["pymysql"]),
    ("mysqlclient", &["MySQLdb"]),
    ("pycryptodome", &["Crypto"]),
    ("pyopenssl", &["OpenSSL"]),
    ("python-multipart", &["multipart", "python_multipart"]),
    ("uvicorn", &["uvicorn"]),
    ("sentry-sdk", &["sentry_sdk"]),
    ("python-jose", &["jose"]),
    ("passlib", &["passlib"]),
    ("email-validator", &["email_validator"]),
    ("pydantic-settings", &["pydantic_settings"]),
];

fn normalise_dist(name: &str) -> String {
    crate::re!(r"[-_.]+").replace_all(&name.to_lowercase(), "-").into_owned()
}

/// Requirement string -> distribution name: `"Django>=4.2; python_version>'3.8'"` -> `django`.
fn req_name(req: &str) -> Option<String> {
    let m = crate::re!(r"^\s*([A-Za-z0-9][A-Za-z0-9._-]*)").captures(req)?;
    Some(normalise_dist(&m[1]))
}

/// Declared Python dependencies: (name, kind, manifest file, line).
fn python_declared(root: &Path, files: &Files) -> Vec<(String, &'static str, String, Option<usize>)> {
    let mut out = Vec::new();
    if let Some(text) = walk::read(root, "pyproject.toml") {
        let mut table = String::new();
        let mut in_array: Option<&'static str> = None;
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if let Some(t) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                table = t.trim_matches(['[', ']']).to_string();
                in_array = None;
                continue;
            }
            let strings: Vec<String> =
                crate::re!(r#"["']([^"']+)["']"#).captures_iter(line).map(|c| c[1].to_string()).collect();
            if let Some(kind) = in_array {
                for s in &strings {
                    if let Some(n) = req_name(s) {
                        out.push((n, kind, "pyproject.toml".into(), Some(i + 1)));
                    }
                }
                if line.contains(']') {
                    in_array = None;
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim().trim_matches('"');
            let array_kind = match table.as_str() {
                "project" if key == "dependencies" => Some("dependency"),
                "project.optional-dependencies" | "dependency-groups" => Some("dev_dependency"),
                _ => None,
            };
            if let Some(kind) = array_kind {
                for s in crate::re!(r#"["']([^"']+)["']"#).captures_iter(value) {
                    if let Some(n) = req_name(&s[1]) {
                        out.push((n, kind, "pyproject.toml".into(), Some(i + 1)));
                    }
                }
                if value.contains('[') && !value.contains(']') {
                    in_array = Some(kind);
                }
                continue;
            }
            // Poetry: [tool.poetry.dependencies], [tool.poetry.group.dev.dependencies], [tool.poetry.dev-dependencies]
            if table.starts_with("tool.poetry") && table.ends_with("dependencies") && key != "python" {
                let kind = if table == "tool.poetry.dependencies" { "dependency" } else { "dev_dependency" };
                out.push((normalise_dist(key), kind, "pyproject.toml".into(), Some(i + 1)));
            }
        }
    }
    for p in files.paths.iter().filter(|p| crate::re!(r"(^|/)requirements[\w.-]*\.(txt|in)$").is_match(p)) {
        let Some(text) = walk::read(root, p) else { continue };
        let kind = if p.contains("dev") || p.contains("test") { "dev_dependency" } else { "dependency" };
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('-') || line.contains("://") {
                continue;
            }
            if let Some(n) = req_name(line) {
                out.push((n, kind, p.clone(), Some(i + 1)));
            }
        }
    }
    out
}

/// Import names per distribution, from an installed virtualenv's metadata.
fn venv_imports(root: &Path) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    for venv in [".venv", "venv", "env", ".env"] {
        let lib = root.join(venv).join("lib");
        let Ok(pythons) = std::fs::read_dir(&lib) else { continue };
        for py in pythons.flatten() {
            let site = py.path().join("site-packages");
            let Ok(entries) = std::fs::read_dir(&site) else { continue };
            for e in entries.flatten() {
                let fname = e.file_name().to_string_lossy().to_string();
                let Some(stem) = fname.strip_suffix(".dist-info") else { continue };
                let dist = normalise_dist(stem.rsplit_once('-').map(|(n, _)| n).unwrap_or(stem));
                let mut names: Vec<String> = Vec::new();
                if let Ok(t) = std::fs::read_to_string(e.path().join("top_level.txt")) {
                    names.extend(t.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
                } else if let Ok(t) = std::fs::read_to_string(e.path().join("RECORD")) {
                    for line in t.lines() {
                        let path = line.split(',').next().unwrap_or("");
                        let top = path.split('/').next().unwrap_or("");
                        if !top.is_empty() && !top.contains(".dist-info") && !top.contains("..") {
                            let top = top.trim_end_matches(".py").to_string();
                            if !names.contains(&top) && !top.ends_with(".pth") {
                                names.push(top);
                            }
                        }
                    }
                }
                if !names.is_empty() {
                    out.insert(dist, names);
                }
            }
        }
    }
    out
}

/// The `[tool.*]` (pyproject) and tool (setup.cfg) sections, without dependency lists.
fn tool_sections(text: &str) -> String {
    let mut out = String::new();
    let mut keep = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            let name = t.trim_matches(['[', ']']);
            keep = !(name == "project"
                || name.starts_with("project.")
                || name == "dependency-groups"
                || name.starts_with("options")
                || name == "metadata"
                || (name.starts_with("tool.poetry") && name.contains("dependencies"))
                || name == "tool.poetry");
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn python(root: &Path, idx: &Index, reach: &Reach, files: &Files, out: &mut Vec<Value>) {
    let declared = python_declared(root, files);
    if declared.is_empty() {
        return;
    }
    let venv = venv_imports(root);
    let used_imports: HashSet<String> =
        reach.packages.iter().filter(|(l, _)| *l == Lang::Py).map(|(_, p)| p.to_lowercase()).collect();
    let anywhere: HashSet<String> = any_packages(idx, Lang::Py).into_iter().map(|p| p.to_lowercase()).collect();
    // pyproject.toml and setup.cfg declare dependencies *and* configure tools:
    // only their tool sections count as naming a package.
    let mut config = ConfigText::load(root, files, &["pyproject.toml", "setup.cfg"]);
    for f in ["pyproject.toml", "setup.cfg"] {
        if let Some(t) = walk::read(root, f) {
            config.text.push_str(&tool_sections(&t));
        }
    }
    let has_tests = files.paths.iter().any(|p| crate::re!(r"(^|/)(test_[^/]*|[^/]*_test|conftest)\.py$").is_match(p));
    let mut seen = HashSet::new();
    for (name, kind, file, line) in declared {
        if !seen.insert(name.clone()) {
            continue;
        }
        // Plugins and stubs load themselves: pytest-*, flake8-*, types-*, *-stubs.
        if name.starts_with("pytest-")
            || name.starts_with("flake8-")
            || name.starts_with("types-")
            || name.ends_with("-stubs")
        {
            continue;
        }
        let imports: Vec<String> = venv
            .get(&name)
            .cloned()
            .or_else(|| {
                PY_IMPORTS.iter().find(|(d, _)| *d == name).map(|(_, i)| i.iter().map(|s| s.to_string()).collect())
            })
            .unwrap_or_else(|| {
                let base = name.replace('-', "_");
                let mut v = vec![base.clone()];
                for prefix in ["python_", "py_", "django_"] {
                    if let Some(rest) = base.strip_prefix(prefix) {
                        v.push(rest.to_string());
                    }
                }
                v
            });
        if imports.iter().any(|i| used_imports.contains(&i.to_lowercase())) {
            continue;
        }
        // Command-line tools and settings-configured packages: named in pyproject [tool.x],
        // setup.cfg, tox.ini, CI, Makefile, Dockerfile, Procfile, pre-commit.
        if config.names(&name) || imports.iter().any(|i| config.names(i)) {
            continue;
        }
        let headers = [format!("[tool.{name}"), format!("[tool:{name}"), format!("[{name}]"), format!("[{name}:")];
        if headers.iter().any(|h| config.text.contains(h.as_str())) {
            continue;
        }
        if name == "pytest" && has_tests {
            continue;
        }
        let only_dead = imports.iter().any(|i| anywhere.contains(&i.to_lowercase()));
        let reason = if only_dead {
            "only unreachable code imports it"
        } else {
            "nothing imports it, and no config, CI or tooling file names it"
        };
        out.push(candidate(
            Lang::Py,
            kind,
            &name,
            &file,
            line,
            reason,
            json!({"ecosystem": "pypi", "only_dead_code": only_dead, "imports": imports, "installed": !venv.is_empty()}),
        ));
    }
}
