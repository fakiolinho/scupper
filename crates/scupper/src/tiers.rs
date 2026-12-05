//! Confidence tiers: how sure we are that a candidate is safe to remove.
//!
//! - **A**: no references of any kind, not framework-wired, old enough. Safe to plan automatically.
//! - **B**: probably dead, but a person must answer one question first (the reasons say which).
//! - **C**: keep. Something references it, or it isn't the kind of code we remove.
//!
//! A candidate gets the lowest tier any rule gives it. Rules only ever lower a tier.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::candidate::Candidate;
use crate::config::Config;

pub const TIERS: &[&str] = &["A", "B", "C"];
const NON_CODE_SUFFIXES: &[&str] =
    &[".scss", ".sass", ".less", ".css", ".json", ".md", ".html", ".svg", ".yml", ".yaml"];

/// Files tools run or load by convention, never by import: test runners, build and lint configs.
static TEST_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|/)(__tests__|__mocks__|tests?|e2e|cypress|spec)/|\.(spec|test|e2e|cy)\.[cm]?[jt]sx?$").unwrap()
});
static TOOL_CONFIG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|/)(\.[\w.-]*rc(\.[cm]?[jt]s|\.json|\.ya?ml)?|[\w.-]+\.config\.[cm]?[jt]s|jest\.\w+\.[cm]?js)$")
        .unwrap()
});
static TEST_HELPER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.(mock|stub|fixture)s?\.[cm]?[jt]sx?$|(^|/)(mocks?|fixtures?|stubs?)/").unwrap());
/// Packages that tools load by name (plugins, presets, loaders, polyfills, git hooks).
static TOOLING_PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(@vue/cli-plugin-|vue-cli-plugin-|@nuxt/|@nuxtjs/|eslint-config-|eslint-plugin-|@typescript-eslint/|babel-preset-|@babel/preset-|babel-plugin-|@babel/plugin-|postcss-|stylelint-|prettier-plugin-|@types/|webpack-|tailwindcss|autoprefixer$|core-js$|regenerator-runtime$|husky$|lint-staged$)|-loader$|-plugin$|-preset$",
    )
    .unwrap()
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    pub tier: String,
    /// Why it isn't tier A (empty for tier A).
    pub reasons: Vec<String>,
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn assess(c: &Candidate, ev: &Map<String, Value>, config: &Config) -> Assessment {
    let mut keep: Vec<String> = Vec::new();
    let mut ask: Vec<String> = Vec::new();
    let s = |k: &str| ev.get(k).and_then(Value::as_str);
    let arr = |k: &str| ev.get(k).and_then(Value::as_array).filter(|a| !a.is_empty());
    let is_dep = c.kind == "dependency" || c.kind == "dev_dependency";

    // ---- C: keep
    if let Some(k) = s("keep") {
        keep.push(format!("kept by {k}"));
    }
    if let Some(why) = s("framework_convention") {
        keep.push(format!("framework convention: {why}"));
    }
    if let Some(refs) = arr("vendor_refs") {
        keep.push(format!("an installed package uses it by name: {}", refs[0].as_str().unwrap_or("")));
    }
    if let Some(routes) = arr("routes") {
        keep.push(format!("used by a route: {}", routes[0].as_str().unwrap_or("")));
    }
    let n = ev.get("text_ref_count").and_then(Value::as_u64).unwrap_or(0);
    if n > 0
        && let Some(first) = arr("text_refs").and_then(|a| a.first())
    {
        keep.push(format!(
            "named in {n} other place{}, e.g. {}:{}",
            plural(n),
            first["file"].as_str().unwrap_or(""),
            first["line"]
        ));
    }
    let member = if c.language == "php" { c.symbol.rsplit("::").next().unwrap_or("") } else { "" };
    if member.starts_with("__") && member != "__construct" {
        keep.push(format!("`{member}` is a magic method PHP calls implicitly"));
    }
    if c.kind == "file" && TEST_FILE.is_match(&c.file) {
        keep.push("test file: test runners run it by name, nothing imports it".into());
    } else if c.kind == "file" && TOOL_CONFIG.is_match(&c.file) {
        keep.push("tool config file: build and lint tools load it by name".into());
    }
    if is_dep && TOOLING_PACKAGE.is_match(&c.symbol) {
        keep.push(format!("`{}` looks like a plugin, preset, loader or polyfill that tools load by name", c.symbol));
    }

    // ---- B: ask a person
    let age = ev.get("age").and_then(Value::as_object);
    let age_flag = |k: &str| age.and_then(|a| a.get(k)).and_then(Value::as_bool).unwrap_or(false);
    let age_days = age.and_then(|a| a.get("age_days")).and_then(Value::as_i64);
    if age_flag("no_git") {
        ask.push("no git history, so its age is unknown".into());
    } else if age_flag("uncommitted") {
        ask.push("has uncommitted changes".into());
    } else if let Some(days) = age_days.filter(|d| *d < config.min_age_days) {
        ask.push(format!("changed {days} days ago: it may not be wired up yet"));
    }
    if c.kind == "enum_member" {
        ask.push("enum values can be stored in databases or sent to other systems".into());
    }
    if c.language == "php" && c.kind == "method" {
        if ev.get("in_interface").and_then(Value::as_bool).unwrap_or(false) {
            ask.push("interface method: every implementation would have to change too".into());
        }
        if ev.get("eloquent_relation").and_then(Value::as_bool).unwrap_or(false) {
            ask.push(
                "Eloquent relationship: requests can load it by name (`with`, `include`) and JSON exposes it in snake_case to other apps"
                    .into(),
            );
        }
        if member == "__construct" {
            ask.push("an unused constructor usually means the whole class is unused".into());
        }
        if c.symbol.contains("\\Http\\Controllers\\") && arr("routes").is_none() {
            ask.push("controller action with no route found: is it routed somewhere we can't see?".into());
        }
    }
    if is_dep {
        if c.detail_bool("only_dead_code") {
            ask.push("only dead code uses it: remove it together with that code".into());
        }
        ask.push("tools can load packages by name; check the build and CI scripts before removing it".into());
    }
    if let Some(over) = c.details.get("overrides").and_then(Value::as_array).and_then(|a| a.first()) {
        ask.push(format!(
            "it implements or overrides `{}`: remove them together, or neither",
            over.as_str().unwrap_or("")
        ));
    }
    if c.detail_bool("parse_errors") {
        ask.push("the file has syntax the parser couldn't read, so the analysis may be incomplete".into());
    }
    if c.kind == "file" && TEST_HELPER.is_match(&c.file) {
        ask.push("looks like a test helper: tests may load it by path or through mocking".into());
    }
    if c.kind == "file" && NON_CODE_SUFFIXES.iter().any(|x| c.file.ends_with(x)) {
        ask.push("stylesheets and data files can be loaded by path at runtime".into());
    }

    if !keep.is_empty() {
        keep.extend(ask);
        return Assessment { tier: "C".into(), reasons: keep };
    }
    if !ask.is_empty() {
        return Assessment { tier: "B".into(), reasons: ask };
    }
    Assessment { tier: "A".into(), reasons: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(language: &str, kind: &str, symbol: &str, file: &str, details: Value) -> Candidate {
        Candidate {
            language: language.into(),
            kind: kind.into(),
            symbol: symbol.into(),
            file: file.into(),
            line: Some(10),
            detector: "scupper".into(),
            reason: "r".into(),
            details: details.as_object().cloned().unwrap_or_default(),
        }
    }

    fn php(symbol: &str) -> Candidate {
        cand("php", "method", symbol, "app/Foo.php", json!({}))
    }

    fn old(extra: Value) -> Map<String, Value> {
        let mut m = json!({"age": {"age_days": 400}}).as_object().unwrap().clone();
        if let Some(e) = extra.as_object() {
            m.extend(e.clone());
        }
        m
    }

    fn check(c: Candidate, ev: Map<String, Value>, tier: &str, why: Option<&str>) {
        let a = assess(&c, &ev, &Config::default());
        assert_eq!(a.tier, tier, "{:?}", a.reasons);
        match why {
            Some(w) => assert!(a.reasons.iter().any(|r| r.contains(w)), "{w} not in {:?}", a.reasons),
            None => assert!(a.reasons.is_empty()),
        }
    }

    #[test]
    fn tier_rules() {
        check(php("App\\Foo::bar"), old(json!({})), "A", None);
        check(
            php("App\\Foo::bar"),
            old(json!({"text_ref_count": 2, "text_refs": [{"file": "x.php", "line": 3}]})),
            "C",
            Some("named in 2 other places"),
        );
        check(php("App\\Foo::bar"), old(json!({"routes": ["routes/api.php:3"]})), "C", Some("used by a route"));
        check(php("App\\Foo::bar"), old(json!({"vendor_refs": ["vendor/p/X.php:1"]})), "C", Some("installed package"));
        check(php("App\\Foo::bar"), old(json!({"keep": "`@scupper-keep` comment"})), "C", Some("kept by"));
        check(php("App\\Foo::__toString"), old(json!({})), "C", Some("magic method"));
        check(
            php("App\\Foo::bar"),
            json!({"age": {"age_days": 3}}).as_object().unwrap().clone(),
            "B",
            Some("changed 3 days ago"),
        );
        check(
            php("App\\Foo::bar"),
            json!({"age": {"uncommitted": true, "age_days": 0}}).as_object().unwrap().clone(),
            "B",
            Some("uncommitted"),
        );
        check(
            php("App\\Foo::bar"),
            json!({"age": {"no_git": true}}).as_object().unwrap().clone(),
            "B",
            Some("no git history"),
        );
        check(
            cand("php", "enum_member", "App\\E::X", "app/E.php", json!({})),
            old(json!({})),
            "B",
            Some("enum values"),
        );
        check(php("App\\Foo::bar"), old(json!({"in_interface": true})), "B", Some("interface method"));
        check(php("App\\Foo::bar"), old(json!({"eloquent_relation": true})), "B", Some("Eloquent relationship"));
        check(php("App\\Http\\Controllers\\FooController::bar"), old(json!({})), "B", Some("no route found"));
        check(cand("ts", "file", "src/a.spec.js", "src/a.spec.js", json!({})), old(json!({})), "C", Some("test file"));
        check(
            cand("ts", "file", "babel.config.js", "babel.config.js", json!({})),
            old(json!({})),
            "C",
            Some("tool config"),
        );
        check(
            cand("ts", "file", "src/x.mock.js", "src/x.mock.js", json!({})),
            old(json!({})),
            "B",
            Some("test helper"),
        );
        check(cand("ts", "file", "a/s.scss", "a/s.scss", json!({})), old(json!({})), "B", Some("stylesheets"));
        check(
            cand("ts", "dependency", "lodash", "package.json", json!({})),
            old(json!({})),
            "B",
            Some("tools can load packages"),
        );
        check(
            cand("py", "dependency", "pyyaml", "pyproject.toml", json!({"only_dead_code": true})),
            old(json!({})),
            "B",
            Some("remove it together"),
        );
        check(
            cand("ts", "dev_dependency", "@vue/cli-plugin-unit-jest", "package.json", json!({})),
            old(json!({})),
            "C",
            Some("plugin, preset"),
        );
        check(php("App\\Foo::bar"), old(json!({})), "A", None);
        let implementer =
            cand("php", "method", "App\\Foo::refund", "app/Foo.php", json!({"overrides": ["App\\Pay::refund"]}));
        check(implementer, old(json!({})), "B", Some("remove them together"));
        check(
            cand("ts", "export", "src/a.ts#x", "src/a.ts", json!({"parse_errors": true})),
            old(json!({})),
            "B",
            Some("syntax"),
        );
    }

    #[test]
    fn min_age_is_configurable() {
        let young = json!({"age": {"age_days": 10}}).as_object().unwrap().clone();
        let c = php("App\\Foo::bar");
        assert_eq!(assess(&c, &young, &Config { min_age_days: 7, ..Config::default() }).tier, "A");
        assert_eq!(assess(&c, &young, &Config::default()).tier, "B");
    }
}
