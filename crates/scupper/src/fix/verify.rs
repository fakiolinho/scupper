//! Verification: install, typecheck, build and test a checkout in a Docker sandbox.
//!
//! A change set is judged against a *baseline*: the same checks on the
//! unmodified code. It passes if every check that passed before still passes.
//! A check that already failed (a test needing a database, a broken build)
//! can't count for or against a change.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MARK: &str = "__SCUPPER_CHECK__";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub language: String,
    pub image: String,
    pub install: String,
    /// Check name -> command, in order.
    pub checks: Vec<(String, String)>,
    pub env: BTreeMap<String, String>,
    /// Named Docker volumes for package caches.
    pub caches: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Outcome {
    pub language: String,
    pub install_ok: bool,
    pub checks: BTreeMap<String, bool>,
    pub timed_out: bool,
    pub log_tail: String,
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());

fn node_major(root: &Path, pkg: &Value) -> u64 {
    for f in [".nvmrc", ".node-version"] {
        if let Ok(t) = std::fs::read_to_string(root.join(f))
            && let Some(m) = DIGITS.find(&t)
        {
            return m.as_str().parse().unwrap_or(22);
        }
    }
    pkg.pointer("/engines/node")
        .and_then(Value::as_str)
        .and_then(|s| DIGITS.find(s))
        .and_then(|m| m.as_str().parse::<u64>().ok())
        .map(|n| n.max(18))
        .unwrap_or(22)
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub fn ts_plan(root: &Path) -> Option<Plan> {
    let pkg = read_json(&root.join("package.json"));
    if pkg.is_null() {
        return None;
    }
    let scripts = pkg.get("scripts").and_then(Value::as_object).cloned().unwrap_or_default();
    let has_dep =
        |n: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg.get(*k).and_then(|d| d.get(n)).is_some());
    let (install, run) = if root.join("pnpm-lock.yaml").exists() {
        ("corepack enable >/dev/null 2>&1; pnpm install --frozen-lockfile", "pnpm run")
    } else if root.join("yarn.lock").exists() {
        ("yarn install --frozen-lockfile --non-interactive", "yarn run")
    } else if root.join("package-lock.json").exists() {
        ("npm ci --no-audit --no-fund", "npm run")
    } else {
        ("npm install --no-audit --no-fund", "npm run")
    };
    let mut checks = Vec::new();
    if let Some(name) = ["typecheck", "type-check", "check-types", "types"].iter().find(|n| scripts.contains_key(**n)) {
        checks.push(("typecheck".into(), format!("{run} {name}")));
    } else if root.join("tsconfig.json").exists() && has_dep("typescript") && !has_dep("nuxt") {
        checks.push(("typecheck".into(), "npx --no-install tsc --noEmit -p .".into()));
    }
    if scripts.contains_key("build") {
        checks.push(("build".into(), format!("{run} build")));
    }
    let test = scripts.get("test").and_then(Value::as_str).unwrap_or("");
    if !test.is_empty() && !test.contains("no test specified") {
        checks.push(("test".into(), format!("{run} test")));
    }
    Some(Plan {
        language: "ts".into(),
        image: format!("node:{}-bookworm", node_major(root, &pkg)),
        install: install.into(),
        checks,
        env: map(&[("CI", "true"), ("NODE_OPTIONS", "--max-old-space-size=3072")]),
        caches: map(&[("scupper-cache-npm", "/root/.npm"), ("scupper-cache-yarn", "/usr/local/share/.cache/yarn")]),
    })
}

pub fn php_plan(root: &Path) -> Option<Plan> {
    let composer = read_json(&root.join("composer.json"));
    if composer.is_null() {
        return None;
    }
    let requires =
        |n: &str| ["require", "require-dev"].iter().any(|k| composer.get(*k).and_then(|d| d.get(n)).is_some());
    let dirs: Vec<&str> =
        ["app", "src", "routes", "config", "database", "tests"].into_iter().filter(|d| root.join(d).is_dir()).collect();
    let dirs = if dirs.is_empty() { ".".to_string() } else { dirs.join(" ") };
    let mut checks = vec![(
        "php-lint".to_string(),
        format!("find {dirs} -name '*.php' -not -path '*/vendor/*' -print0 | xargs -0 -n1 -P4 php -l >/dev/null"),
    )];
    if requires("laravel/framework") {
        checks.push((
            "artisan".into(),
            "cp -n .env.example .env 2>/dev/null; php artisan key:generate --force >/dev/null && php artisan route:list >/dev/null && php artisan config:cache >/dev/null".into(),
        ));
    }
    if root.join("phpunit.xml").exists() || root.join("phpunit.xml.dist").exists() {
        let runner = if requires("pestphp/pest") { "vendor/bin/pest" } else { "vendor/bin/phpunit" };
        checks.push(("test".into(), runner.into()));
    }
    Some(Plan {
        language: "php".into(),
        image: "composer:2".into(),
        install: "composer install --no-interaction --no-progress --ignore-platform-reqs --no-scripts".into(),
        checks,
        env: map(&[("COMPOSER_CACHE_DIR", "/tmp/composer-cache"), ("APP_ENV", "testing")]),
        caches: map(&[("scupper-cache-composer", "/tmp/composer-cache")]),
    })
}

pub fn py_plan(root: &Path) -> Option<Plan> {
    let pyproject = root.join("pyproject.toml").exists();
    let reqs: Vec<String> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with("requirements") && n.ends_with(".txt"))
        .collect();
    if !pyproject && reqs.is_empty() {
        return None;
    }
    let install = if pyproject {
        "pip install -q -e '.[dev]' 2>/dev/null || pip install -q -e .".to_string()
    } else {
        reqs.iter().map(|r| format!("pip install -q -r {r}")).collect::<Vec<_>>().join(" && ")
    };
    let mut checks =
        vec![("compile".to_string(), "python -m compileall -q -x '/(\\.venv|venv|node_modules)/' .".to_string())];
    if root.join("tests").is_dir() || root.join("test").is_dir() {
        checks.push(("test".into(), "pip install -q pytest >/dev/null 2>&1; python -m pytest -q -x".into()));
    }
    Some(Plan {
        language: "py".into(),
        image: "python:3.12-slim".into(),
        install,
        checks,
        env: BTreeMap::new(),
        caches: map(&[("scupper-cache-pip", "/root/.cache/pip")]),
    })
}

pub fn plan_for(root: &Path, language: &str) -> Option<Plan> {
    match language {
        "ts" => ts_plan(root),
        "php" => php_plan(root),
        "py" => py_plan(root),
        _ => None,
    }
}

/// The shell script the container runs: install, then each check, with markers to parse.
pub fn script(plan: &Plan) -> String {
    let mut lines = vec![
        // Links to the original repo's node_modules/vendor (used for scanning) aren't valid in here.
        "for d in node_modules vendor .venv; do [ -L \"$d\" ] && rm -f \"$d\"; done".to_string(),
        format!(
            "( {} ) > /tmp/install.log 2>&1; echo \"{MARK} install $?\"; tail -n 30 /tmp/install.log",
            plan.install
        ),
    ];
    for (name, cmd) in &plan.checks {
        lines.push(format!(
            "( {cmd} ) > /tmp/{name}.log 2>&1; rc=$?; echo \"{MARK} {name} $rc\"; [ $rc -ne 0 ] && tail -n 40 /tmp/{name}.log"
        ));
    }
    lines.push("true".into());
    lines.join("\n")
}

/// Parse a container's output into an outcome.
pub fn parse(plan: &Plan, output: &str, timed_out: bool) -> Outcome {
    let re = Regex::new(&format!(r"{MARK} (\S+) (\d+)")).unwrap();
    let marks: BTreeMap<String, String> =
        re.captures_iter(output).map(|c| (c[1].to_string(), c[2].to_string())).collect();
    let tail: String = output.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect();
    Outcome {
        language: plan.language.clone(),
        install_ok: marks.get("install").map(String::as_str) == Some("0"),
        checks: plan.checks.iter().map(|(n, _)| (n.clone(), marks.get(n).map(String::as_str) == Some("0"))).collect(),
        timed_out,
        log_tail: tail,
    }
}

/// Run a plan against a private copy of `checkout` in Docker (the checkout is mounted read-only).
pub fn run(checkout: &Path, plan: &Plan, timeout: Duration) -> Result<Outcome, String> {
    let mut cmd = Command::new("docker");
    cmd.args(["run", "--rm", "--network", "bridge", "--memory", "6g", "--security-opt", "no-new-privileges"]);
    for (k, v) in &plan.env {
        cmd.args(["-e", &format!("{k}={v}")]);
    }
    for (name, path) in &plan.caches {
        cmd.args(["-v", &format!("{name}:{path}")]);
    }
    let src = checkout.canonicalize().map_err(|e| e.to_string())?;
    cmd.args(["-v", &format!("{}:/src:ro", src.display()), "-w", "/work", &plan.image, "sh", "-c"]);
    cmd.arg(format!("mkdir -p /work && cp -a /src/. /work/ && {}", script(plan)));
    let child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("docker isn't available: {e}"))?;
    let id = child.id();
    let waiter = std::thread::spawn(move || child.wait_with_output());
    let start = std::time::Instant::now();
    while !waiter.is_finished() {
        if start.elapsed() > timeout {
            let _ = Command::new("kill").arg(id.to_string()).status();
            let out = waiter.join().map_err(|_| "docker run panicked".to_string())?.map_err(|e| e.to_string())?;
            return Ok(parse(plan, &String::from_utf8_lossy(&out.stdout), true));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let out = waiter.join().map_err(|_| "docker run panicked".to_string())?.map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok(parse(plan, &text, false))
}

/// Did anything that worked on the baseline stop working?
pub fn judge(baseline: &Outcome, after: &Outcome) -> Vec<String> {
    let mut problems = Vec::new();
    if baseline.install_ok && !after.install_ok {
        problems.push(format!("{}: install broke", after.language));
    }
    for (name, ok) in &baseline.checks {
        if *ok && !after.checks.get(name).copied().unwrap_or(false) {
            problems.push(format!("{}: `{name}` passed before and fails now", after.language));
        }
    }
    problems
}

/// Does the baseline prove anything? At least one check passed (lint needs no install).
pub fn comparable(baseline: &Outcome) -> bool {
    baseline.checks.values().any(|ok| *ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        Plan {
            language: "php".into(),
            image: "composer:2".into(),
            install: "composer install".into(),
            checks: vec![("php-lint".into(), "true".into()), ("test".into(), "vendor/bin/phpunit".into())],
            env: BTreeMap::new(),
            caches: BTreeMap::new(),
        }
    }

    #[test]
    fn outcomes_are_judged_against_the_baseline() {
        let p = plan();
        let base = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(base.install_ok && base.checks["php-lint"] && !base.checks["test"] && comparable(&base));
        let same = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(judge(&base, &same).is_empty()); // a test that already failed doesn't count
        let broke = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 2\n{MARK} test 0\n"), false);
        assert_eq!(judge(&base, &broke), ["php: `php-lint` passed before and fails now"]);
        let nothing = parse(&p, &format!("{MARK} install 1\n"), false);
        assert!(!comparable(&nothing));
        // A failed install still leaves lint as evidence.
        let lint_only = parse(&p, &format!("{MARK} install 1\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(comparable(&lint_only));
    }

    #[test]
    fn plans_follow_the_project() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"build": "vite build", "test": "vitest"}, "devDependencies": {"typescript": "5"}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("yarn.lock"), "").unwrap();
        std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();
        std::fs::write(dir.path().join(".nvmrc"), "20\n").unwrap();
        let p = ts_plan(dir.path()).unwrap();
        assert_eq!(p.image, "node:20-bookworm");
        assert!(p.install.starts_with("yarn install"));
        let names: Vec<&str> = p.checks.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["typecheck", "build", "test"]);
        assert!(script(&p).contains(&format!("{MARK} build")));
    }
}
