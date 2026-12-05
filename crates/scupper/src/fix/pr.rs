//! Pull requests for verified change sets: the description a reviewer reads,
//! and opening it (push the branch, then `gh pr create`).
//!
//! The description is written for a two-minute review: what's removed and why
//! each item is dead, what was checked before and after, how to replay the
//! analysis and how to undo the change.

use std::path::Path;
use std::process::Command;

use serde_json::{Map, Value, json};

use crate::candidate::Candidate;
use crate::scan::ScanResult;

const REPO: &str = "https://github.com/fakiolinho/scupper";

fn what(c: &Candidate) -> String {
    if c.kind == "file" {
        // What the file declares (`OrderShipped`), else its name.
        let declares: Vec<String> = c
            .details
            .get("declares")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|d| format!("`{}`", d.rsplit(['\\', '#']).next().unwrap_or(d)))
            .collect();
        return if declares.is_empty() {
            "the whole file".into()
        } else {
            format!("the whole file: {}", declares.join(", "))
        };
    }
    if c.language == "php" {
        return format!("`{}`", c.symbol.rsplit('\\').next().unwrap_or(&c.symbol));
    }
    match c.symbol.split_once('#') {
        Some((_, n)) => format!("`{n}`"),
        None => format!("`{}`", c.symbol),
    }
}

fn age(ev: &Map<String, Value>) -> String {
    match ev.get("age").and_then(|a| a.get("age_days")).and_then(Value::as_i64) {
        Some(d) if d >= 365 => format!("{:.1} years ago", d as f64 / 365.0),
        Some(d) => format!("{d} days ago"),
        None => "unknown".into(),
    }
}

fn esc(t: &str) -> String {
    t.replace('|', "\\|").replace('\n', " ")
}

/// What the evidence step checked, in a few words.
fn checked(ev: &Map<String, Value>) -> String {
    let refs = ev.get("text_ref_count").and_then(Value::as_u64).unwrap_or(0);
    let mut parts = vec![if refs == 0 { "no text references".to_string() } else { format!("{refs} text references") }];
    if ev.get("routes").is_none() && ev.get("vendor_refs").is_none() {
        parts.push("not framework-wired".into());
    }
    parts.join(", ")
}

/// The pull request's title and Markdown body for one verified change set.
pub fn describe(set: &Value, removed: &[&Candidate], scan: &ScanResult, fix_run: &str) -> (String, String) {
    let area = set["name"].as_str().unwrap_or("").to_string();
    let n = removed.len();
    let files: std::collections::BTreeSet<&str> = removed.iter().map(|c| c.file.as_str()).collect();
    let title = format!(
        "Remove unused code in {} ({} item{})",
        files
            .iter()
            .next()
            .map(|f| {
                let parts: Vec<&str> = f.split('/').collect();
                parts[..parts.len().saturating_sub(1)].iter().take(2).copied().collect::<Vec<_>>().join("/")
            })
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| ".".into()),
        n,
        if n == 1 { "" } else { "s" }
    );

    let mut b: Vec<String> = Vec::new();
    let shortstat = set.pointer("/edit/shortstat").and_then(Value::as_str).unwrap_or("");
    b.push(format!(
        "This removes **{n} unused item{}** ({shortstat}). Every change is a deletion: nothing is added or rewritten. Scupper checked that each edited file is the original with text taken out.",
        if n == 1 { "" } else { "s" }
    ));
    b.push(String::new());
    b.push("## What's removed".into());
    b.push(String::new());
    b.push("| Where | Kind | What | Last changed | Why it's dead | Checked |".into());
    b.push("|---|---|---|---|---|---|".into());
    for c in removed {
        let ev = scan.evidence_of(c);
        let at = match c.line {
            Some(l) => format!("`{}:{l}`", c.file),
            None => format!("`{}`", c.file),
        };
        b.push(format!("| {at} | {} | {} | {} | {} | {} |", c.kind, what(c), age(&ev), esc(&c.reason), checked(&ev)));
    }
    let imports = set.pointer("/edit/edit/imports_removed").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    if imports > 0 {
        b.push(String::new());
        b.push(format!(
            "Also removes {imports} import{} that only the removed code used.",
            if imports == 1 { "" } else { "s" }
        ));
    }

    b.push(String::new());
    b.push("## How it was checked".into());
    b.push(String::new());
    b.push("- **Reachability:** Scupper's engine found no path from any entry point (routes, configs, scripts, tests, framework conventions) to this code.".into());
    b.push("- **Evidence:** no other file names it the way code would, no route or installed package uses it, and it hasn't changed recently.".into());
    b.push("- **Re-check:** after the edit, the engine ran again: no new parse errors, and none of the removed code is reported as still present.".into());
    if let Some(langs) = set.get("verify").and_then(Value::as_object) {
        b.push("- **Verification** in Docker, compared with the same checks on the unchanged code:".into());
        b.push(String::new());
        b.push("  | Check | Before | After |".into());
        b.push("  |---|---|---|".into());
        for (lang, v) in langs {
            let before = set.pointer(&format!("/baseline/{lang}/checks")).and_then(Value::as_object);
            for (check, after) in v.get("checks").and_then(Value::as_object).into_iter().flatten() {
                let was = before.and_then(|b| b.get(check)).and_then(Value::as_bool);
                let mark = |ok: Option<bool>| match ok {
                    Some(true) => "✅ passes",
                    Some(false) => "❌ fails",
                    None => "—",
                };
                b.push(format!("  | {lang} `{check}` | {} | {} |", mark(was), mark(after.as_bool())));
            }
        }
        b.push(String::new());
        b.push("  A check that already failed before this change can't count for or against it.".into());
    }

    b.push(String::new());
    b.push("## Replay and undo".into());
    b.push(String::new());
    b.push(format!(
        "- **Replay the analysis:** `scupper replay {}` shows exactly what the scan saw. Fix run: `{fix_run}`, change set `{area}`.",
        scan.run_id
    ));
    b.push("- **Undo:** revert this pull request. Nothing else changed.".into());
    b.push(
        "- **Keep something:** add a `@scupper-keep` comment above it, or a pattern in `scupper.toml`, and it won't be proposed again."
            .into(),
    );
    b.push(String::new());
    b.push(format!("---\nOpened by [Scupper]({REPO}), which finds dead code and removes it with proof."));
    (title, b.join("\n") + "\n")
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("couldn't run {:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr).trim().chars().take(500).collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Push the change set's commit to the repository's `origin` remote as `branch`, and open
/// a pull request against the branch the fix started from. `gh` is the GitHub CLI
/// (`SCUPPER_GH` overrides it, for tests).
pub fn open(origin: &Path, checkout: &Path, branch: &str, title: &str, body: &Path) -> Result<Value, String> {
    let base = run(Command::new("git").args(["rev-parse", "--abbrev-ref", "HEAD"]).current_dir(origin))?;
    if base == "HEAD" {
        return Err("the repository is on a detached HEAD: check out the branch pull requests should target".into());
    }
    let remote = run(Command::new("git").args(["remote", "get-url", "origin"]).current_dir(origin))
        .map_err(|_| "the repository has no `origin` remote to push the branch to".to_string())?;
    let existing = run(Command::new("git").args(["ls-remote", "--heads", &remote, branch]).current_dir(checkout))?;
    if !existing.is_empty() {
        return Err(format!("branch {branch} already exists on origin"));
    }
    run(Command::new("git")
        .args(["push", "--quiet", &remote, &format!("HEAD:refs/heads/{branch}")])
        .current_dir(checkout))?;
    let gh = std::env::var("SCUPPER_GH").unwrap_or_else(|_| "gh".into());
    let url = run(Command::new(gh)
        .args(["pr", "create", "--base", &base, "--head", branch, "--title", title, "--body-file"])
        .arg(body)
        .current_dir(origin))?;
    Ok(json!({ "branch": branch, "base": base, "url": url.lines().last().unwrap_or(&url) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .output()
            .unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    fn candidate() -> Candidate {
        Candidate {
            language: "php".into(),
            kind: "method".into(),
            symbol: "App\\Reports\\Mailer::archive".into(),
            file: "app/Reports/Mailer.php".into(),
            line: Some(12),
            detector: "scupper".into(),
            reason: "nothing reachable uses this member by name".into(),
            details: Map::new(),
        }
    }

    #[test]
    fn the_description_says_what_why_how_checked_and_how_to_undo() {
        let c = candidate();
        let mut evidence = Map::new();
        evidence.insert(c.id(), json!({ "text_ref_count": 0, "age": { "age_days": 800 } }));
        let scan = ScanResult {
            run_id: "scan-1".into(),
            root: "/r".into(),
            candidates: vec![c.clone()],
            config: Default::default(),
            evidence,
            assessments: HashMap::new(),
            errors: vec![],
            warnings: vec![],
            engine: Value::Null,
            seconds: 0.0,
        };
        let set = json!({
            "name": "php-app-reports",
            "edit": { "shortstat": "1 file changed, 4 deletions(-)", "edit": { "imports_removed": [] } },
            "baseline": { "php": { "checks": { "php-lint": true, "test": false } } },
            "verify": { "php": { "checks": { "php-lint": true, "test": false } } },
        });
        let (title, body) = describe(&set, &[&c], &scan, "fix-1");
        assert_eq!(title, "Remove unused code in app/Reports (1 item)");
        for want in [
            "`app/Reports/Mailer.php:12`",
            "`Mailer::archive`",
            "2.2 years ago",
            "no text references",
            "| php `php-lint` | ✅ passes | ✅ passes |",
            "| php `test` | ❌ fails | ❌ fails |",
            "`scupper replay scan-1`",
            "revert this pull request",
        ] {
            assert!(body.contains(want), "missing {want:?} in:\n{body}");
        }
    }

    #[test]
    fn opening_pushes_the_branch_to_origin_and_calls_gh() {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        let repo = tmp.path().join("repo");
        let checkout = tmp.path().join("checkout");
        sh(tmp.path(), &["init", "-q", "--bare", remote.to_str().unwrap()]);
        sh(tmp.path(), &["init", "-q", "-b", "main", repo.to_str().unwrap()]);
        std::fs::write(repo.join("a.txt"), "a\nb\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "init"]);
        sh(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
        sh(&repo, &["push", "-q", "origin", "main"]);
        sh(tmp.path(), &["clone", "-q", repo.to_str().unwrap(), checkout.to_str().unwrap()]);
        std::fs::write(checkout.join("a.txt"), "a\n").unwrap();
        sh(&checkout, &["commit", "-qam", "Remove b"]);
        // A stand-in for the GitHub CLI: records its arguments, prints a URL.
        let gh = tmp.path().join("gh");
        let log = tmp.path().join("gh.log");
        std::fs::write(&gh, format!("#!/bin/sh\necho \"$@\" > {}\necho https://example.test/pull/7\n", log.display()))
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let body = tmp.path().join("body.md");
        std::fs::write(&body, "body").unwrap();
        // SAFETY: tests in this module don't read SCUPPER_GH concurrently with other tests.
        unsafe { std::env::set_var("SCUPPER_GH", &gh) };
        let r = open(&repo, &checkout, "scupper/php-x", "Remove unused code", &body).unwrap();
        unsafe { std::env::remove_var("SCUPPER_GH") };
        assert_eq!(r["url"], "https://example.test/pull/7");
        assert_eq!(r["base"], "main");
        let pushed = Command::new("git")
            .args(["--git-dir", remote.to_str().unwrap(), "show", "scupper/php-x:a.txt"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&pushed.stdout), "a\n");
        let args = std::fs::read_to_string(&log).unwrap();
        assert!(
            args.starts_with("pr create --base main --head scupper/php-x --title Remove unused code --body-file"),
            "{args}"
        );
        // A second time, the branch exists: refuse rather than overwrite.
        let again = open(&repo, &checkout, "scupper/php-x", "t", &body);
        assert!(again.unwrap_err().contains("already exists"));
    }
}
