//! `scupper fix`: remove tier A dead code, one verified change set at a time.
//!
//! Everything happens in private clones under `~/.scupper/fixes/<run>/`, never
//! in your working tree:
//!
//! 1. clone the repository at HEAD and scan the clone;
//! 2. group tier A candidates into change sets (by language and area, size-capped);
//! 3. per set: clone, delete (deletion-only, proved), remove the imports the
//!    deletion orphaned, commit, write a patch;
//! 4. re-run the engine: what was removed must be gone, with no new parse errors;
//! 5. verify in Docker against a baseline of the unmodified code; a failing set
//!    is split in half (twice at most) to save the parts that pass;
//! 6. write a pull request description for each verified set (`prs/<set>.md`);
//! 7. with `--pr`, push each verified set to `scupper/<set>` on the repository's
//!    `origin` remote and open a pull request; with `--branches`, push it to a
//!    local branch instead. Those are the only writes outside the work directory.
//!
//! The whole run is a Jackline run: each step is a scoped, budgeted, journaled tool.

pub mod edit;
pub mod fixer;
pub mod plan;
pub mod pr;
pub mod verify;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use jackline_core::entry::EffectClass;
use serde_json::{Value, json};

use crate::candidate::Candidate;
use crate::journal::{Budget, Run};
use crate::scan::{self, ScanResult};
use plan::ChangeSet;

pub const TOOLS: &[&str] =
    &["apply_change_set", "engine_recheck", "verify_checkout", "run_fixer", "create_branch", "open_pull_request"];

pub struct Options {
    pub verify: bool,
    pub branches: bool,
    /// Open a pull request for each verified set (pushes to the `origin` remote).
    pub pr: bool,
    pub only: Vec<String>,
    pub max_files: usize,
    /// Let the CI fixer try to repair sets that fail verification.
    pub fixer: Option<FixerOptions>,
}

pub struct FixerOptions {
    pub model: String,
    /// Most to spend on one change set, and on the whole run (USD).
    pub max_usd_set: f64,
    pub max_usd_run: f64,
}

pub struct FixResult {
    pub run_id: String,
    pub origin: PathBuf,
    pub scan: ScanResult,
    pub workdir: PathBuf,
    pub head: String,
    pub sets: Vec<Value>,
    pub skipped: Vec<Value>,
    pub seconds: f64,
}

impl FixResult {
    pub fn to_json(&self) -> Value {
        json!({
            "run_id": self.run_id,
            "scan_run_id": self.scan.run_id,
            "root": self.origin,
            "head": self.head,
            "workdir": self.workdir,
            "sets": self.sets,
            "skipped": self.skipped,
            "seconds": (self.seconds * 10.0).round() / 10.0,
        })
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").args(args).current_dir(cwd).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A private clone sharing objects with `source`. Installed packages are linked
/// (read-only use by the evidence checks), never installed into the clone.
fn clone(source: &Path, dest: &Path, link_from: &Path) -> Result<(), String> {
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let status = Command::new("git")
        .args(["clone", "--quiet", "--shared"])
        .arg(source)
        .arg(dest)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("git clone of {} failed", source.display()));
    }
    let mut linked = String::new();
    for d in ["node_modules", "vendor"] {
        let src = link_from.join(d);
        if src.is_dir() && !dest.join(d).exists() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(src.canonicalize().map_err(|e| e.to_string())?, dest.join(d))
                .map_err(|e| e.to_string())?;
            linked.push_str(&format!("/{d}\n"));
        }
    }
    // A `.gitignore` entry like `node_modules/` matches directories only, not
    // these links: keep them out of every commit explicitly.
    if !linked.is_empty() {
        let exclude = dest.join(".git/info/exclude");
        let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
        text.push_str(&linked);
        std::fs::create_dir_all(exclude.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&exclude, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply_change_set(base: &Path, workdir: &Path, origin: &Path, set: &ChangeSet) -> Result<Value, String> {
    let dest = workdir.join("sets").join(&set.name);
    clone(base, &dest, origin)?;
    let result = edit::apply(&dest, &set.candidates)?;
    if result.removed.is_empty() {
        return Ok(json!({ "name": set.name, "applied": false, "edit": result.to_json() }));
    }
    git(&dest, &["add", "-A"])?;
    // Deletion-only holds for the commit too: files may be modified or deleted, never added.
    let staged = git(&dest, &["diff", "--cached", "--name-status"])?;
    if let Some(added) = staged.lines().find(|l| !(l.starts_with('M') || l.starts_with('D'))) {
        return Err(format!("the change set would add a file, which removal never does: {added}"));
    }
    let mut msg = vec![format!("Remove {} unused item(s) ({})", result.removed.len(), set.name), String::new()];
    msg.extend(result.removed.iter().map(|c| format!("- {} {}", c.kind, c.symbol)));
    if !result.imports_removed.is_empty() {
        msg.push(String::new());
        msg.push(format!("Also removes {} import(s) only the removed code used.", result.imports_removed.len()));
    }
    msg.push(String::new());
    msg.push("Found and removed by Scupper (deletion-only, verified against a baseline).".into());
    git(
        &dest,
        &["-c", "user.name=Scupper", "-c", "user.email=scupper@localhost", "commit", "-q", "-m", &msg.join("\n")],
    )?;
    let patches = workdir.join("patches");
    std::fs::create_dir_all(&patches).map_err(|e| e.to_string())?;
    let patch = patches.join(format!("{}.patch", set.name));
    std::fs::write(&patch, git(&dest, &["format-patch", "-1", "--stdout"])? + "\n").map_err(|e| e.to_string())?;
    Ok(json!({
        "name": set.name,
        "applied": true,
        "checkout": dest,
        "commit": git(&dest, &["rev-parse", "HEAD"])?,
        "patch": patch,
        "shortstat": git(&dest, &["diff", "--shortstat", "HEAD~1", "HEAD"])?,
        "edit": result.to_json(),
    }))
}

fn engine_recheck(checkout: &Path, removed: &[Candidate], base_parse_errors: u64) -> Value {
    let raw = scupper_engine::analyse(checkout, &["ts", "php", "py"]);
    let found: Vec<(String, String)> = raw["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| (c["kind"].as_str().unwrap_or("").to_string(), c["symbol"].as_str().unwrap_or("").to_string()))
        .collect();
    let still: Vec<&str> = removed
        .iter()
        .filter(|r| r.kind != "file" && r.details.get("removal").and_then(Value::as_str) == Some("declaration"))
        .filter(|r| found.contains(&(r.kind.clone(), r.symbol.clone())))
        .map(|r| r.symbol.as_str())
        .collect();
    let parse_errors = parse_errors(&raw);
    json!({
        "ok": still.is_empty() && parse_errors <= base_parse_errors,
        "still_reported": still,
        "parse_errors": parse_errors,
        "candidates_after": found.len(),
    })
}

fn parse_errors(engine: &Value) -> u64 {
    engine
        .pointer("/stats/languages")
        .or_else(|| engine.get("languages"))
        .and_then(Value::as_object)
        .map(|l| l.values().filter_map(|v| v["parse_errors"].as_u64()).sum())
        .unwrap_or(0)
}

/// After the fixer: commit its result onto the set, prove it's still only deletions of the
/// base, re-check with the engine and verify again. Returns the problems left and the checks.
#[allow(clippy::too_many_arguments)]
fn recheck_fixed(
    run: &mut Run,
    cx: &Ctx,
    checkout: &Path,
    set: &ChangeSet,
    removed: &[Candidate],
    result: &Value,
    plans: &std::collections::BTreeMap<String, Option<verify::Plan>>,
    baselines: &std::collections::BTreeMap<String, verify::Outcome>,
) -> Result<(Vec<String>, Value), String> {
    git(checkout, &["add", "-A"])?;
    let staged = git(checkout, &["diff", "--cached", "--name-status", "HEAD~1"])?;
    for line in staged.lines() {
        let (status, path) = line.split_once('\t').unwrap_or((line, ""));
        match status.chars().next() {
            Some('D') => {}
            Some('M') => {
                let old = Command::new("git")
                    .args(["show", &format!("HEAD~1:{path}")])
                    .current_dir(checkout)
                    .output()
                    .map_err(|e| e.to_string())?
                    .stdout;
                let new = std::fs::read(checkout.join(path)).map_err(|e| e.to_string())?;
                edit::check_deletion_only(&old, &new).map_err(|e| format!("{path}: {e}"))?;
            }
            _ => return Err(format!("the fixer's result adds a file: {line}")),
        }
    }
    git(
        checkout,
        &["-c", "user.name=Scupper", "-c", "user.email=scupper@localhost", "commit", "-q", "--amend", "--no-edit"],
    )?;
    let kept: Vec<Candidate> = removed
        .iter()
        .filter(|c| !result["restored"].as_array().is_some_and(|r| r.iter().any(|id| id == &json!(c.id()))))
        .cloned()
        .collect();
    let recheck = engine_recheck(checkout, &kept, cx.parse_errors);
    if recheck["ok"] != true {
        return Ok((vec!["the engine re-check failed after the fixer".into()], json!({ "recheck": recheck })));
    }
    let mut problems = Vec::new();
    let mut checks = serde_json::Map::new();
    let langs: std::collections::BTreeSet<String> = set.candidates.iter().map(|c| c.language.clone()).collect();
    for lang in langs {
        let (Some(Some(plan)), Some(base)) = (plans.get(&lang), baselines.get(&lang)) else { continue };
        if !verify::comparable(base) {
            continue;
        }
        let after_v = run
            .call("verify_checkout", EffectClass::ReadOnly, json!({ "checkout": checkout, "plan": plan }), || {
                verify::run(checkout, plan, Duration::from_secs(3600)).map(|o| serde_json::to_value(o).unwrap())
            })
            .map_err(|e| e.to_string())?;
        let after: verify::Outcome = serde_json::from_value(after_v).map_err(|e| e.to_string())?;
        problems.extend(verify::judge(base, &after));
        checks.insert(lang, json!(after.checks));
    }
    // Keep the patch in step with the amended commit.
    let patch = cx.workdir.join("patches").join(format!("{}.patch", set.name));
    std::fs::write(&patch, git(checkout, &["format-patch", "-1", "--stdout"])? + "\n").map_err(|e| e.to_string())?;
    Ok((problems, Value::Object(checks)))
}

fn create_branch(repo: &Path, checkout: &Path, branch: &str) -> Result<Value, String> {
    if git(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
        return Err(format!("branch {branch} already exists in {}", repo.display()));
    }
    git(checkout, &["push", "--quiet", &repo.to_string_lossy(), &format!("HEAD:refs/heads/{branch}")])?;
    Ok(json!({ "branch": branch, "commit": git(checkout, &["rev-parse", "HEAD"])? }))
}

struct Ctx<'a> {
    /// What the fixer has spent so far in this run (USD).
    spent: std::cell::Cell<f64>,
    run_id: &'a str,
    scan: &'a ScanResult,
    base: &'a Path,
    origin: &'a Path,
    workdir: &'a Path,
    opts: &'a Options,
    parse_errors: u64,
}

fn agent(run: &mut Run, cx: &Ctx, sets: Vec<ChangeSet>) -> Result<Vec<Value>, String> {
    let mut plans: std::collections::BTreeMap<String, Option<verify::Plan>> = Default::default();
    let mut baselines: std::collections::BTreeMap<String, verify::Outcome> = Default::default();
    let mut queue: std::collections::VecDeque<(ChangeSet, u32)> = sets.into_iter().map(|s| (s, 0)).collect();
    let mut results = Vec::new();
    let err = |e: crate::journal::JournalError| e.to_string();
    while let Some((set, depth)) = queue.pop_front() {
        let step = format!("Change set {}/{} {}", results.len() + 1, results.len() + queue.len() + 1, set.name);
        crate::progress::start(format!("{step}: removing"));
        let mut out =
            json!({ "name": set.name, "language": set.language, "depth": depth, "size": set.candidates.len() });
        let applied = run
            .call(
                "apply_change_set",
                EffectClass::Idempotent,
                json!({ "set": set.name, "candidates": set.candidates.iter().map(Candidate::id).collect::<Vec<_>>() }),
                || apply_change_set(cx.base, cx.workdir, cx.origin, &set),
            )
            .map_err(err)?;
        out["edit"] = applied.clone();
        if applied["applied"] != true {
            out["status"] = json!("nothing to remove");
            results.push(out);
            continue;
        }
        let checkout = PathBuf::from(applied["checkout"].as_str().unwrap_or(""));
        let removed_ids: Vec<&str> = applied
            .pointer("/edit/removed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let removed: Vec<Candidate> =
            set.candidates.iter().filter(|c| removed_ids.contains(&c.id().as_str())).cloned().collect();
        let recheck = run
            .call("engine_recheck", EffectClass::ReadOnly, json!({ "checkout": checkout }), || {
                Ok(engine_recheck(&checkout, &removed, cx.parse_errors))
            })
            .map_err(err)?;
        out["recheck"] = recheck.clone();
        let mut status = "edited".to_string();
        if recheck["ok"] != true {
            status = "failed: the engine still reports what was removed, or parse errors appeared".into();
        } else if cx.opts.verify {
            let mut problems: Vec<String> = Vec::new();
            let mut proven = false;
            let mut evidence: Vec<String> = Vec::new();
            let mut no_checks = false;
            let mut logs: Vec<String> = Vec::new();
            let langs: std::collections::BTreeSet<String> = set.candidates.iter().map(|c| c.language.clone()).collect();
            for lang in langs {
                let plan = plans.entry(lang.clone()).or_insert_with(|| verify::plan_for(cx.base, &lang)).clone();
                let Some(plan) = plan else { continue };
                if !baselines.contains_key(&lang) {
                    crate::progress::label(format!("{step}: checking the unchanged code first ({lang} baseline)"));
                    let b = run
                        .call(
                            "verify_checkout",
                            EffectClass::ReadOnly,
                            json!({ "checkout": cx.base, "plan": plan }),
                            || {
                                verify::run(cx.base, &plan, Duration::from_secs(3600))
                                    .map(|o| serde_json::to_value(o).unwrap())
                            },
                        )
                        .map_err(err)?;
                    baselines.insert(lang.clone(), serde_json::from_value(b).map_err(|e| e.to_string())?);
                }
                let base = &baselines[&lang];
                out["baseline"][&lang] = json!({
                    "install_ok": base.install_ok,
                    "checks": base.checks,
                    "log_tail": if base.install_ok { String::new() } else { base.log_tail.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect() },
                });
                if plan.checks.is_empty() {
                    no_checks = true;
                }
                if !verify::comparable(base) {
                    continue;
                }
                evidence.extend(verify::evidence(base).into_iter().map(|e| format!("{lang} {e}")));
                crate::progress::label(format!("{step}: verifying ({lang})"));
                let after_v = run
                    .call(
                        "verify_checkout",
                        EffectClass::ReadOnly,
                        json!({ "checkout": checkout, "plan": plan }),
                        || {
                            verify::run(&checkout, &plan, Duration::from_secs(3600))
                                .map(|o| serde_json::to_value(o).unwrap())
                        },
                    )
                    .map_err(err)?;
                let after: verify::Outcome = serde_json::from_value(after_v).map_err(|e| e.to_string())?;
                let why = verify::judge(base, &after);
                out["verify"][&lang] = json!({ "ok": why.is_empty(), "problems": why, "checks": after.checks, "log_tail": if why.is_empty() { String::new() } else { after.log_tail.clone() } });
                if !why.is_empty() {
                    logs.push(after.log_tail.clone());
                }
                problems.extend(why);
                proven = true;
            }
            // The CI fixer gets one try before the set is split (original sets only).
            if !problems.is_empty()
                && depth == 0
                && let Some(fx) = &cx.opts.fixer
                && cx.spent.get() < fx.max_usd_run
            {
                let removed: Vec<Candidate> =
                    set.candidates.iter().filter(|c| removed_ids.contains(&c.id().as_str())).cloned().collect();
                let failure = fixer::Failure { problems: problems.clone(), log_tail: logs.join("\n...\n") };
                let limits =
                    fixer::Limits { max_turns: 16, max_usd: fx.max_usd_set.min(fx.max_usd_run - cx.spent.get()) };
                crate::progress::label(format!("{step}: the CI fixer is working on it"));
                let result = run
                    .call(
                        "run_fixer",
                        EffectClass::Idempotent,
                        json!({ "set": set.name, "model": fx.model, "problems": problems }),
                        || {
                            let mut model = fixer::Anthropic::from_env()?;
                            fixer::repair(&mut model, &fx.model, &checkout, &removed, &failure, &limits)
                        },
                    )
                    .map_err(err)?;
                cx.spent.set(cx.spent.get() + result["usd"].as_f64().unwrap_or(0.0));
                out["fixer"] = result.clone();
                let set_commit = git(&checkout, &["rev-parse", "HEAD"])?.trim().to_string();
                let back = |checkout: &Path| {
                    let _ = git(checkout, &["reset", "-q", "--hard", &set_commit]);
                };
                if result["changed"] == true && result["fixed"] == true {
                    match recheck_fixed(run, cx, &checkout, &set, &removed, &result, &plans, &baselines) {
                        Ok((after_problems, verify_json)) => {
                            out["fixer"]["verify"] = verify_json;
                            if after_problems.is_empty() {
                                problems.clear();
                                let restored = result["restored"].as_array().map(Vec::len).unwrap_or(0);
                                evidence.push(format!(
                                    "after the fixer{}",
                                    if restored > 0 { format!(", {restored} item(s) kept") } else { String::new() }
                                ));
                                out["edit"]["shortstat"] =
                                    json!(git(&checkout, &["diff", "--shortstat", "HEAD~1", "HEAD"])?);
                            } else {
                                out["fixer"]["still_failing"] = json!(after_problems);
                                back(&checkout);
                            }
                        }
                        Err(e) => {
                            out["fixer"]["rejected"] = json!(e);
                            back(&checkout);
                        }
                    }
                } else {
                    back(&checkout);
                }
            }
            if !problems.is_empty() {
                status = format!("failed: {}", problems.join("; "));
                if set.candidates.len() > 1 && depth < 2 {
                    let half = set.candidates.len() / 2;
                    for (i, part) in
                        [set.candidates[..half].to_vec(), set.candidates[half..].to_vec()].into_iter().enumerate()
                    {
                        queue.push_back((
                            ChangeSet {
                                name: format!("{}.{}", set.name, i + 1),
                                language: set.language.clone(),
                                area: set.area.clone(),
                                candidates: part,
                            },
                            depth + 1,
                        ));
                    }
                    status.push_str(" (split in two and retried)");
                }
            } else if proven {
                status = format!("verified ({})", evidence.join(", "));
            } else if no_checks {
                status = "unverified: the project defines no build, type-check or test commands (the engine re-check passed)".into();
            } else {
                status = "unverified: the baseline had no passing checks to compare against".into();
            }
        }
        out["status"] = json!(status);
        crate::progress::label(format!("{step}: {status}"));
        crate::progress::finish();
        let verified = status.starts_with("verified");
        if verified {
            // The pull request description, written whether or not it's opened, so it can be reviewed.
            let removed_ids: Vec<&str> = out
                .pointer("/edit/edit/removed")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let removed: Vec<&Candidate> =
                set.candidates.iter().filter(|c| removed_ids.contains(&c.id().as_str())).collect();
            let (title, body) = pr::describe(&out, &removed, cx.scan, cx.run_id);
            let dir = cx.workdir.join("prs");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let body_path = dir.join(format!("{}.md", set.name));
            std::fs::write(&body_path, &body).map_err(|e| e.to_string())?;
            out["pr_title"] = json!(title);
            out["pr_body"] = json!(body_path);
            if cx.opts.pr {
                let branch = format!("scupper/{}", set.name);
                out["pull_request"] = run
                    .call(
                        "open_pull_request",
                        EffectClass::Irreversible,
                        json!({ "repo": cx.origin, "branch": branch, "title": title }),
                        || pr::open(cx.origin, &checkout, &branch, &title, &body_path),
                    )
                    .map_err(err)?;
            }
        }
        if cx.opts.branches && verified {
            let branch = format!("scupper/{}", set.name);
            out["branch"] = run
                .call(
                    "create_branch",
                    EffectClass::Irreversible,
                    json!({ "repo": cx.origin, "branch": branch }),
                    || create_branch(cx.origin, &checkout, &branch),
                )
                .map_err(err)?;
        }
        results.push(out);
    }
    Ok(results)
}

pub fn fix(root: &Path, journal: &Path, home: &Path, opts: Options) -> Result<FixResult, String> {
    let started = Instant::now();
    let origin = root.canonicalize().map_err(|_| format!("not a directory: {}", root.display()))?;
    if !origin.join(".git").exists() {
        return Err(format!("{} isn't a git repository: scupper fix works on commits", origin.display()));
    }
    let run_id = scan::new_run_id("fix");
    let workdir = home.join("fixes").join(&run_id);
    let base = workdir.join("base");
    clone(&origin, &base, &origin)?;
    let head = git(&base, &["rev-parse", "HEAD"])?;

    // Scan the clone, so spans match exactly the code being edited.
    let scanned = scan::scan(&base, journal)?;
    let mut removable = Vec::new();
    let mut skipped = Vec::new();
    for c in scanned.in_tier("A") {
        match plan::removable(c) {
            Some(why) => skipped.push(json!({ "id": c.id(), "kind": c.kind, "symbol": c.symbol, "why": why })),
            None => removable.push(c.clone()),
        }
    }
    let mut sets = plan::plan(&removable, opts.max_files, plan::MAX_LINES);
    if !opts.only.is_empty() {
        sets.retain(|s| opts.only.contains(&s.name));
    }
    let parse_errors = parse_errors(&scanned.engine);
    let input = json!({ "root": origin, "head": head, "scan": scanned.run_id, "sets": sets.iter().map(|s| &s.name).collect::<Vec<_>>(), "verify": opts.verify, "branches": opts.branches, "pr": opts.pr });
    let mut run =
        Run::start(journal, &run_id, input, TOOLS, Budget { minutes: 360, steps: 400 }).map_err(|e| e.to_string())?;
    let cx = Ctx {
        spent: std::cell::Cell::new(0.0),
        run_id: &run_id,
        scan: &scanned,
        base: &base,
        origin: &origin,
        workdir: &workdir,
        opts: &opts,
        parse_errors,
    };
    let results = match agent(&mut run, &cx, sets) {
        Ok(r) => r,
        Err(e) => {
            run.fail(&e);
            return Err(format!("fix run {run_id} failed: {e}"));
        }
    };
    run.finish(&json!({ "sets": results })).map_err(|e| e.to_string())?;
    let out = FixResult {
        run_id,
        origin: origin.clone(),
        scan: scanned,
        workdir: workdir.clone(),
        head,
        sets: results,
        skipped,
        seconds: started.elapsed().as_secs_f64(),
    };
    let _ = std::fs::write(workdir.join("fix.json"), serde_json::to_string_pretty(&out.to_json()).unwrap());
    Ok(out)
}
