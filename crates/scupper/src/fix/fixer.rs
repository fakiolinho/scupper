//! The CI fixer: an agent that repairs a change set that failed verification,
//! without being able to add code.
//!
//! Its only ways to change anything are to **restore** one removed item (the
//! set keeps less) or to **delete whole lines that mention removed code** (a
//! test of a deleted function, a stale reference). It can read files and
//! search, but it can't write text. The working tree is always rebuilt from
//! the change set's base commit: `apply(kept candidates)`, then the extra
//! deletions, so every result is a deletion of the original, and the caller
//! checks that again before re-verifying.
//!
//! The model is Claude, over the Messages API (Rust has no official SDK, so
//! this is plain HTTP). Spend is capped per set; the caller caps the run.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use super::edit;
use crate::candidate::Candidate;

pub const DEFAULT_MODEL: &str = "claude-opus-5-5";

/// USD per million tokens: input, output, cache read. Cache writes cost 1.25x input.
fn prices(model: &str) -> (f64, f64, f64) {
    match model {
        m if m.starts_with("claude-haiku-5-5") => (0.10, 0.50, 0.01),
        m if m.starts_with("claude-sonnet-5-5") || m.starts_with("claude-sonnet-5") => (2.0, 10.0, 0.10),
        m if m.starts_with("claude-opus-5-5") => (4.0, 20.0, 0.20),
        m if m.starts_with("claude-fable-5-2") => (8.0, 40.0, 0.20),
        // Unknown: price it like the most expensive model, so caps stay caps.
        _ => (10.0, 50.0, 1.0),
    }
}

/// What a response's `usage` cost.
pub fn cost(model: &str, usage: &Value) -> f64 {
    let (i, o, r) = prices(model);
    let n = |k: &str| usage.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    (n("input_tokens") * i
        + n("cache_creation_input_tokens") * i * 1.25
        + n("cache_read_input_tokens") * r
        + n("output_tokens") * o)
        / 1_000_000.0
}

/// Sends one Messages API request body, returns the response body.
pub trait Model {
    fn send(&mut self, body: &Value) -> Result<Value, String>;
}

/// Claude over HTTP. Credentials: `ANTHROPIC_API_KEY`, or `ANTHROPIC_AUTH_TOKEN` (a bearer token).
pub struct Anthropic {
    auth: (String, String),
    url: String,
    agent: ureq::Agent,
}

impl Anthropic {
    pub fn from_env() -> Result<Anthropic, String> {
        let auth = if let Ok(k) = std::env::var("ANTHROPIC_API_KEY")
            && !k.is_empty()
        {
            ("x-api-key".to_string(), k)
        } else if let Ok(t) = std::env::var("ANTHROPIC_AUTH_TOKEN")
            && !t.is_empty()
        {
            ("authorization".to_string(), format!("Bearer {t}"))
        } else {
            return Err(
                "the fixer needs Claude API credentials: set ANTHROPIC_API_KEY (or ANTHROPIC_AUTH_TOKEN)".into()
            );
        };
        let base = std::env::var("ANTHROPIC_BASE_URL").unwrap_or_else(|_| "https://api.anthropic.com".into());
        Ok(Anthropic {
            auth,
            url: format!("{}/v1/messages", base.trim_end_matches('/')),
            agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(600)).build(),
        })
    }
}

impl Model for Anthropic {
    fn send(&mut self, body: &Value) -> Result<Value, String> {
        let mut last = String::new();
        for attempt in 0..3 {
            let req = self
                .agent
                .post(&self.url)
                .set(&self.auth.0, &self.auth.1)
                .set("anthropic-version", "2026-10-21")
                .set("content-type", "application/json");
            let req = if body.get("fallbacks").is_some() {
                req.set("anthropic-beta", "server-side-fallback-2026-07-01")
            } else {
                req
            };
            match req.send_json(body.clone()) {
                Ok(resp) => return resp.into_json::<Value>().map_err(|e| e.to_string()),
                // Overloaded, rate-limited or a server error: wait and retry.
                Err(ureq::Error::Status(code, resp)) if code == 429 || code >= 500 => {
                    last = format!("HTTP {code}: {}", resp.into_string().unwrap_or_default());
                    std::thread::sleep(Duration::from_secs(5 << attempt));
                }
                Err(ureq::Error::Status(code, resp)) => {
                    return Err(format!("HTTP {code}: {}", resp.into_string().unwrap_or_default()));
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("the Claude API kept failing: {last}"))
    }
}

pub struct Limits {
    pub max_turns: usize,
    pub max_usd: f64,
}

/// What failed, as the caller saw it.
pub struct Failure {
    pub problems: Vec<String>,
    pub log_tail: String,
}

/// The fixer's edits on top of the base commit.
#[derive(Default)]
struct State {
    restored: BTreeSet<String>,
    /// Extra deletions: (path, exact whole-line text removed).
    deletions: Vec<(String, String)>,
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").args(args).current_dir(cwd).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// A path inside the checkout, never `.git` or outside it.
fn inside(checkout: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.trim_start_matches("./");
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|p| p == ".." || p == ".git") {
        return Err(format!("`{rel}` isn't a path inside the repository"));
    }
    Ok(checkout.join(rel))
}

/// Rebuild the working tree: base commit, the set's removals minus restored ones, then the extra deletions.
fn materialize(checkout: &Path, removed: &[Candidate], state: &State) -> Result<String, String> {
    git(checkout, &["checkout", "-q", "HEAD~1", "--", "."])?;
    // Files the set deleted come back with the checkout; files it never had stay as they are.
    let kept: Vec<Candidate> = removed.iter().filter(|c| !state.restored.contains(&c.id())).cloned().collect();
    edit::apply(checkout, &kept)?;
    for (path, text) in &state.deletions {
        let p = inside(checkout, path)?;
        let current = std::fs::read_to_string(&p).map_err(|e| format!("{path}: {e}"))?;
        match current.matches(text.as_str()).count() {
            1 => std::fs::write(&p, current.replacen(text.as_str(), "", 1)).map_err(|e| e.to_string())?,
            0 => {
                return Err(format!(
                    "{path}: the deleted lines are no longer there (a restore brought back a different version)"
                ));
            }
            _ => return Err(format!("{path}: the deleted lines occur more than once")),
        }
    }
    git(checkout, &["diff", "--stat", "HEAD~1", "--", "."]).map(|s| s.lines().last().unwrap_or("").trim().to_string())
}

fn tools() -> Value {
    let obj = |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false });
    json!([
        {
            "name": "read_file",
            "description": "Read lines of a file in the repository as it is now (after the removals). Line numbers are 1-based. Returns at most 400 lines.",
            "strict": true,
            "input_schema": obj(json!({
                "path": {"type": "string", "description": "Path relative to the repository root."},
                "start_line": {"type": "integer", "description": "First line to read (1-based)."},
                "end_line": {"type": "integer", "description": "Last line to read (inclusive)."}
            }), &["path", "start_line", "end_line"])
        },
        {
            "name": "search",
            "description": "Find lines containing a fixed string, across the repository as it is now. Returns at most 60 matches as path:line:text.",
            "strict": true,
            "input_schema": obj(json!({"text": {"type": "string", "description": "The exact text to look for."}}), &["text"])
        },
        {
            "name": "restore",
            "description": "Put back one removed item, by its id from the list of removals. Use this when the failure shows the item is still needed. The change set then removes one item fewer.",
            "strict": true,
            "input_schema": obj(json!({"id": {"type": "string", "description": "The removed item's id."}}), &["id"])
        },
        {
            "name": "delete_lines",
            "description": "Delete whole lines of a file, when they only exist to use removed code (for example a test of a removed function, or a reference to a removed constant). The lines must mention a removed item by name. Deleting is the only edit available: nothing can be added or rewritten.",
            "strict": true,
            "input_schema": obj(json!({
                "path": {"type": "string"},
                "start_line": {"type": "integer"},
                "end_line": {"type": "integer"},
                "why": {"type": "string", "description": "Why these lines only exist for the removed code."}
            }), &["path", "start_line", "end_line", "why"])
        },
        {
            "name": "finish",
            "description": "Stop. Call it once your edits should make the failing checks pass again, or when nothing within these tools can fix the failure.",
            "strict": true,
            "input_schema": obj(json!({
                "fixed": {"type": "boolean", "description": "Whether you expect the failing checks to pass now."},
                "summary": {"type": "string", "description": "One or two sentences: what failed and what you did."}
            }), &["fixed", "summary"])
        }
    ])
}

const SYSTEM: &str = "You repair a change set that removes dead code, after a check that passed before the removal started failing.\n\n\
You can only make the change set smaller or remove more: restore a removed item, or delete whole lines that exist only to use removed code. You can't write or rewrite code, and you can't disable checks. If the failure can't be fixed that way, restore what's needed or call finish with fixed=false: keeping a little dead code is always better than a wrong change.\n\n\
Never delete a test, assertion or check just because it fails. Delete lines only when they reference a removed item and would be dead without it; if a test covers live behaviour, restore the removed item instead.\n\n\
Work from the failure log: find the file and line it points at, read around it, decide, act, then call finish. Be brief.";

fn describe(removed: &[Candidate], failure: &Failure, diff: &str) -> String {
    let mut s = String::from("The change set removed these items:\n\n");
    for c in removed {
        let at = match c.line {
            Some(l) => format!("{}:{l}", c.file),
            None => c.file.clone(),
        };
        s.push_str(&format!("- id `{}`: {} `{}` at {at}\n", c.id(), c.kind, c.symbol));
    }
    s.push_str("\nWhat broke, compared with the unchanged code:\n\n");
    for p in &failure.problems {
        s.push_str(&format!("- {p}\n"));
    }
    let tail: String = failure.log_tail.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect();
    s.push_str(&format!("\nThe end of the failing check's output:\n\n```\n{tail}\n```\n"));
    let d: String = diff.chars().take(20_000).collect();
    s.push_str(&format!("\nThe change set's diff:\n\n```diff\n{d}\n```\n"));
    s
}

/// A removed item's name, as code would mention it.
fn names(c: &Candidate) -> Vec<String> {
    if c.kind == "file" {
        let mut out: Vec<String> = c
            .details
            .get("declares")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|d| d.rsplit(['\\', '#', '.', ':']).next().unwrap_or(d).to_string())
            .collect();
        let stem = c.file.rsplit('/').next().unwrap_or(&c.file);
        out.push(stem.split('.').next().unwrap_or(stem).to_string());
        return out;
    }
    vec![c.symbol.rsplit(['\\', '#', '.', ':']).next().unwrap_or(&c.symbol).trim_start_matches('$').to_string()]
}

fn tool(
    checkout: &Path,
    removed: &[Candidate],
    state: &mut State,
    name: &str,
    input: &Value,
) -> Result<String, String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| input.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    match name {
        "read_file" => {
            let text =
                std::fs::read_to_string(inside(checkout, &s("path"))?).map_err(|e| format!("{}: {e}", s("path")))?;
            let (a, b) = (n("start_line").max(1), n("end_line").max(1));
            let b = b.min(a + 399);
            Ok(text.lines().enumerate().skip(a - 1).take(b + 1 - a).map(|(i, l)| format!("{}: {l}\n", i + 1)).collect())
        }
        "search" => {
            let out = Command::new("git")
                .args([
                    "grep",
                    "-n",
                    "-I",
                    "-F",
                    "--untracked",
                    "-e",
                    &s("text"),
                    "--",
                    ".",
                    ":!node_modules",
                    ":!vendor",
                ])
                .current_dir(checkout)
                .output()
                .map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out.stdout);
            let lines: Vec<&str> = text.lines().take(60).collect();
            Ok(if lines.is_empty() { "no matches".into() } else { lines.join("\n") })
        }
        "restore" => {
            let id = s("id");
            let c = removed.iter().find(|c| c.id() == id).ok_or(format!("no removed item has id `{id}`"))?;
            state.restored.insert(id.clone());
            let stat = materialize(checkout, removed, state)?;
            Ok(format!("restored {} `{}`; the change set is now: {stat}", c.kind, c.symbol))
        }
        "delete_lines" => {
            let path = s("path");
            let text = std::fs::read_to_string(inside(checkout, &path)?).map_err(|e| format!("{path}: {e}"))?;
            let (a, b) = (n("start_line"), n("end_line"));
            let lines: Vec<&str> = text.split_inclusive('\n').collect();
            if a == 0 || b < a || b > lines.len() {
                return Err(format!("{path} has {} lines; {a}-{b} isn't a range in it", lines.len()));
            }
            if b + 1 - a > 200 {
                return Err("at most 200 lines per deletion".into());
            }
            let block: String = lines[a - 1..b].concat();
            let live: Vec<String> =
                removed.iter().filter(|c| !state.restored.contains(&c.id())).flat_map(names).collect();
            if !live.iter().any(|nm| !nm.is_empty() && block.contains(nm.as_str())) {
                return Err(format!(
                    "refused: lines {a}-{b} of {path} don't mention any removed item ({}). Only lines that use removed code can be deleted.",
                    live.join(", ")
                ));
            }
            state.deletions.push((path.clone(), block));
            match materialize(checkout, removed, state) {
                Ok(stat) => Ok(format!("deleted lines {a}-{b} of {path}; the change set is now: {stat}")),
                Err(e) => {
                    state.deletions.pop();
                    let _ = materialize(checkout, removed, state);
                    Err(e)
                }
            }
        }
        other => Err(format!("unknown tool `{other}`")),
    }
}

/// Run the fixer on a change set's checkout (the set's commit is HEAD; its base is HEAD~1).
/// Leaves the working tree with the fixer's result, uncommitted. Returns what it did and spent.
pub fn repair(
    model: &mut dyn Model,
    model_name: &str,
    checkout: &Path,
    removed: &[Candidate],
    failure: &Failure,
    limits: &Limits,
) -> Result<Value, String> {
    let diff = git(checkout, &["diff", "HEAD~1", "HEAD"])?;
    let mut state = State::default();
    let mut messages = vec![json!({ "role": "user", "content": describe(removed, failure, &diff) })];
    let mut spent = 0.0;
    let mut actions: Vec<Value> = Vec::new();
    let mut finish: Option<Value> = None;
    let mut stopped = String::new();
    for turn in 0..limits.max_turns {
        let mut body = json!({
            "model": model_name,
            "max_tokens": 16000,
            "system": SYSTEM,
            "tools": tools(),
            "tool_choice": {"type": "auto"},
            "output_config": {"effort": "medium"},
            "cache_control": {"type": "ephemeral"},
            "messages": messages,
        });
        // On a safety decline, re-run on a fallback model inside the same call (models that support it).
        if ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"].iter().any(|m| model_name.starts_with(m)) {
            body["fallbacks"] = json!("default");
        }
        let resp = model.send(&body)?;
        spent += cost(resp.get("model").and_then(Value::as_str).unwrap_or(model_name), &resp["usage"]);
        let stop = resp["stop_reason"].as_str().unwrap_or("");
        let content = resp["content"].clone();
        // The whole content goes back unchanged (thinking blocks included).
        messages.push(json!({ "role": "assistant", "content": content }));
        if stop == "refusal" || stop == "max_tokens" {
            stopped = format!("the model stopped ({stop}) at turn {}", turn + 1);
            break;
        }
        let calls: Vec<Value> =
            content.as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use").cloned().collect();
        if calls.is_empty() {
            stopped = "the model ended without calling finish".into();
            break;
        }
        let mut results = Vec::new();
        for call in &calls {
            let name = call["name"].as_str().unwrap_or("");
            let input = &call["input"];
            if name == "finish" {
                finish = Some(input.clone());
                results.push(json!({ "type": "tool_result", "tool_use_id": call["id"], "content": "ok" }));
                continue;
            }
            let r = tool(checkout, removed, &mut state, name, input);
            if matches!(name, "restore" | "delete_lines") {
                actions.push(
                    json!({ "tool": name, "input": input, "ok": r.is_ok(), "result": r.clone().unwrap_or_else(|e| e) }),
                );
            }
            results.push(match r {
                Ok(text) => json!({ "type": "tool_result", "tool_use_id": call["id"], "content": text }),
                Err(e) => json!({ "type": "tool_result", "tool_use_id": call["id"], "content": e, "is_error": true }),
            });
        }
        messages.push(json!({ "role": "user", "content": results }));
        if finish.is_some() {
            break;
        }
        if spent >= limits.max_usd {
            stopped = format!("the budget of ${:.2} ran out", limits.max_usd);
            break;
        }
    }
    if finish.is_none() && stopped.is_empty() {
        stopped = format!("{} turns without finishing", limits.max_turns);
    }
    let changed = !state.restored.is_empty() || !state.deletions.is_empty();
    Ok(json!({
        "fixed": finish.as_ref().and_then(|f| f["fixed"].as_bool()).unwrap_or(false),
        "summary": finish.as_ref().and_then(|f| f["summary"].as_str()).unwrap_or(&stopped),
        "changed": changed,
        "restored": state.restored,
        "deletions": state.deletions.iter().map(|(p, t)| json!({ "path": p, "lines": t.lines().count() })).collect::<Vec<_>>(),
        "actions": actions,
        "usd": (spent * 10_000.0).round() / 10_000.0,
        "turns": messages.len() / 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Plays back scripted responses, and keeps the requests it was sent.
    struct Script {
        replies: VecDeque<Value>,
        sent: Vec<Value>,
    }

    impl Model for Script {
        fn send(&mut self, body: &Value) -> Result<Value, String> {
            self.sent.push(body.clone());
            self.replies.pop_front().ok_or_else(|| "script ran out".to_string())
        }
    }

    fn reply(calls: &[(&str, Value)]) -> Value {
        let content: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (name, input))| json!({ "type": "tool_use", "id": format!("toolu_{i}"), "name": name, "input": input }))
            .collect();
        json!({
            "model": "claude-opus-5-5",
            "stop_reason": "tool_use",
            "content": content,
            "usage": { "input_tokens": 1000, "output_tokens": 200, "cache_read_input_tokens": 0 },
        })
    }

    const LIB: &str = "def used():\n    return 1\n\n\ndef dead():\n    return 2\n";
    const TEST: &str = "from lib import dead, used\n\n\ndef test_used():\n    assert used() == 1\n\n\ndef test_dead():\n    assert dead() == 2\n";

    /// A repository whose change set (HEAD) removed `dead` from lib.py; its base is HEAD~1.
    fn setup() -> (tempfile::TempDir, Candidate) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .output()
                .unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        std::fs::write(dir.join("lib.py"), LIB).unwrap();
        std::fs::write(dir.join("test_lib.py"), TEST).unwrap();
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "base"]);
        let start = LIB.find("def dead").unwrap();
        let c = Candidate {
            language: "py".into(),
            kind: "function".into(),
            symbol: "lib.py#dead".into(),
            file: "lib.py".into(),
            line: Some(5),
            detector: "scupper".into(),
            reason: "no reachable code uses it".into(),
            details: json!({ "removal": "declaration", "start_byte": start, "end_byte": LIB.len() - 1 })
                .as_object()
                .cloned()
                .unwrap(),
        };
        edit::apply(dir, std::slice::from_ref(&c)).unwrap();
        git(&["commit", "-qam", "remove dead"]);
        (tmp, c)
    }

    fn failure() -> Failure {
        Failure {
            problems: vec!["py: `test` passed before and fails now".into()],
            log_tail: "ImportError: cannot import name 'dead' from 'lib' (test_lib.py:1)".into(),
        }
    }

    #[test]
    fn deletes_a_test_of_the_removed_code_but_nothing_unrelated() {
        let (tmp, c) = setup();
        let dir = tmp.path();
        let mut model = Script {
            replies: VecDeque::from([
                reply(&[("search", json!({ "text": "dead" }))]),
                // Unrelated lines (the test of live code): refused.
                reply(&[(
                    "delete_lines",
                    json!({ "path": "test_lib.py", "start_line": 4, "end_line": 5, "why": "fails" }),
                )]),
                // The test of the removed function.
                reply(&[(
                    "delete_lines",
                    json!({ "path": "test_lib.py", "start_line": 8, "end_line": 9, "why": "tests dead()" }),
                )]),
                reply(&[("finish", json!({ "fixed": true, "summary": "Deleted the test of dead()." }))]),
            ]),
            sent: vec![],
        };
        let r = repair(
            &mut model,
            "claude-opus-5-5",
            dir,
            std::slice::from_ref(&c),
            &failure(),
            &Limits { max_turns: 8, max_usd: 1.0 },
        )
        .unwrap();
        assert_eq!(r["fixed"], true, "{r}");
        assert_eq!(r["actions"][0]["ok"], false); // the unrelated deletion
        assert!(r["actions"][0]["result"].as_str().unwrap().contains("don't mention any removed item"));
        assert_eq!(r["actions"][1]["ok"], true);
        let test = std::fs::read_to_string(dir.join("test_lib.py")).unwrap();
        assert!(test.contains("def test_used") && !test.contains("def test_dead"), "{test}");
        assert!(edit::is_subsequence(test.as_bytes(), TEST.as_bytes()));
        assert!(!std::fs::read_to_string(dir.join("lib.py")).unwrap().contains("def dead"));
        // The request: Opus 5.5, explicit effort, auto tool choice, caching, fallbacks, strict tools.
        let first = &model.sent[0];
        assert_eq!(first["model"], "claude-opus-5-5");
        assert_eq!(first["output_config"]["effort"], "medium");
        assert_eq!(first["tool_choice"]["type"], "auto");
        assert_eq!(first["cache_control"]["type"], "ephemeral");
        assert_eq!(first["fallbacks"], "default");
        assert!(first["tools"].as_array().unwrap().iter().all(|t| t["strict"] == true));
        assert!(first["messages"][0]["content"].as_str().unwrap().contains(&c.id()));
        // 4 turns of 1000 in + 200 out at $4/$20 per million.
        assert!((r["usd"].as_f64().unwrap() - 4.0 * (0.004 + 0.004)).abs() < 1e-9, "{r}");
    }

    #[test]
    fn restoring_puts_the_item_back() {
        let (tmp, c) = setup();
        let dir = tmp.path();
        let mut model = Script {
            replies: VecDeque::from([
                reply(&[("restore", json!({ "id": c.id() }))]),
                reply(&[("finish", json!({ "fixed": true, "summary": "dead() is still tested." }))]),
            ]),
            sent: vec![],
        };
        let r = repair(
            &mut model,
            "claude-opus-5-5",
            dir,
            std::slice::from_ref(&c),
            &failure(),
            &Limits { max_turns: 8, max_usd: 1.0 },
        )
        .unwrap();
        assert_eq!(r["restored"], json!([c.id()]));
        assert_eq!(std::fs::read_to_string(dir.join("lib.py")).unwrap(), LIB);
    }

    #[test]
    fn stops_at_the_budget() {
        let (tmp, c) = setup();
        let read = || reply(&[("read_file", json!({ "path": "lib.py", "start_line": 1, "end_line": 3 }))]);
        let mut model = Script { replies: (0..20).map(|_| read()).collect(), sent: vec![] };
        // $0.008 per turn: a $0.02 cap allows three turns.
        let r = repair(
            &mut model,
            "claude-opus-5-5",
            tmp.path(),
            &[c],
            &failure(),
            &Limits { max_turns: 20, max_usd: 0.02 },
        )
        .unwrap();
        assert_eq!(model.sent.len(), 3);
        assert_eq!(r["fixed"], false);
        assert!(r["summary"].as_str().unwrap().contains("budget"), "{r}");
    }

    #[test]
    fn paths_stay_inside_the_repository() {
        let dir = Path::new("/tmp/x");
        for bad in ["../etc/passwd", "/etc/passwd", ".git/config", "a/../../b", ""] {
            assert!(inside(dir, bad).is_err(), "{bad}");
        }
        assert!(inside(dir, "src/a.py").is_ok());
    }
}
