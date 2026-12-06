//! `scupper report`: a Markdown report of a scan, for people to review.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};

use crate::candidate::{Candidate, KINDS};
use crate::scan::ScanResult;
use crate::tiers::TIERS;

fn title(tier: &str) -> &'static str {
    match tier {
        "A" => "Tier A: no references found, safe to plan",
        "B" => "Tier B: probably dead, one question first",
        _ => "Tier C: keep",
    }
}

fn where_(c: &Candidate) -> String {
    match c.line {
        Some(l) => format!("`{}:{l}`", c.file),
        None => format!("`{}`", c.file),
    }
}

fn name(c: &Candidate) -> String {
    if c.kind == "file" {
        return format!("`{}`", c.file);
    }
    if c.language == "php" && c.symbol.contains("::") {
        return format!("`{}`", c.symbol.rsplit('\\').next().unwrap_or(&c.symbol));
    }
    if let Some((_, n)) = c.symbol.split_once('#') {
        return format!("`{n}`");
    }
    format!("`{}`", c.symbol)
}

pub fn age(ev: &Map<String, Value>) -> String {
    let a = ev.get("age");
    if a.and_then(|a| a.get("uncommitted")).and_then(Value::as_bool).unwrap_or(false) {
        return "uncommitted".into();
    }
    match a.and_then(|a| a.get("age_days")).and_then(Value::as_i64) {
        None => "—".into(),
        Some(d) if d >= 365 => format!("{:.1} y", d as f64 / 365.0),
        Some(d) => format!("{d} d"),
    }
}

fn esc(t: &str) -> String {
    t.replace('|', "\\|").replace('\n', " ")
}

fn reason_kind(reason: &str) -> String {
    for (prefix, label) in [
        ("named in", "named in other files (text reference)"),
        ("used by a route", "used by a Laravel route"),
        ("kept by", "kept by configuration"),
        ("an installed package", "an installed package uses it by name (framework hook or package option)"),
        ("framework convention", "framework convention"),
    ] {
        if reason.starts_with(prefix) {
            return label.into();
        }
    }
    reason.into()
}

pub fn stack_line(r: &ScanResult) -> String {
    let langs = r.engine.get("languages").and_then(Value::as_object);
    let Some(langs) = langs.filter(|l| !l.is_empty()) else { return "nothing to scan".into() };
    let names = |k: &str| {
        match k {
            "ts" => "TS/JS",
            "php" => "PHP",
            "py" => "Python",
            other => other,
        }
        .to_string()
    };
    let parts: Vec<String> = langs
        .iter()
        .map(|(k, v)| {
            let lines = v["lines"].as_u64().unwrap_or(0);
            format!("{} ({} files, {} lines)", names(k), v["files"], thousands(lines))
        })
        .collect();
    let fw: Vec<&str> =
        r.engine.get("frameworks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    format!("{}; {}", parts.join(", "), if fw.is_empty() { "no framework detected".into() } else { fw.join(", ") })
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn render(r: &ScanResult, generated: &str, links: &crate::ui::Links) -> String {
    let where_ = |c: &Candidate| -> String {
        let at = where_(c);
        match links.target(&c.file, c.line) {
            Some(url) => format!("[{at}]({url})"),
            None => at,
        }
    };
    let mut out: Vec<String> = Vec::new();
    let repo = r.root.rsplit('/').next().unwrap_or(&r.root);
    out.push(format!("# Dead code report: {repo}"));
    out.push(String::new());
    out.push(format!("- **Repository:** `{}`", r.root));
    out.push(format!("- **Stack:** {}", stack_line(r)));
    out.push(format!("- **Scan:** `{}` (replay with `scupper replay {}`)", r.run_id, r.run_id));
    out.push(format!("- **Generated:** {generated}"));
    let keep = if r.config.keep.is_empty() {
        String::new()
    } else {
        format!("; keep patterns: {}", r.config.keep.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", "))
    };
    out.push(format!("- **Rules:** code changed in the last {} days is never tier A{keep}", r.config.min_age_days));
    for e in &r.errors {
        out.push(format!("- **Error:** {}", esc(e)));
    }
    for w in &r.warnings {
        out.push(format!("- **Warning:** {}", esc(w)));
    }
    out.push(String::new());

    // Summary
    let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
    for c in &r.candidates {
        *counts.entry((r.tier(c), c.kind.as_str())).or_default() += 1;
    }
    out.push("## Summary".into());
    out.push(String::new());
    out.push(format!(
        "| Kind | {} | Total |",
        TIERS.iter().map(|t| format!("Tier {t}")).collect::<Vec<_>>().join(" | ")
    ));
    out.push(format!("|---|{}", "---:|".repeat(TIERS.len() + 1)));
    for k in KINDS.iter().filter(|k| r.candidates.iter().any(|c| c.kind == **k)) {
        let row: Vec<usize> = TIERS.iter().map(|t| counts.get(&(*t, *k)).copied().unwrap_or(0)).collect();
        out.push(format!(
            "| {k} | {} | {} |",
            row.iter().map(usize::to_string).collect::<Vec<_>>().join(" | "),
            row.iter().sum::<usize>()
        ));
    }
    let totals: Vec<usize> = TIERS.iter().map(|t| r.in_tier(t).len()).collect();
    out.push(format!(
        "| **all** | {} | **{}** |",
        totals.iter().map(|n| format!("**{n}**")).collect::<Vec<_>>().join(" | "),
        totals.iter().sum::<usize>()
    ));
    out.push(String::new());
    out.push("A candidate is what the engine found unreachable. The tier says how sure Scupper is after checking text references in other files, framework wiring (such as Laravel routes), installed packages, git history and keep rules. Nothing has been changed.".into());
    out.push(String::new());

    // Tier A, grouped by file
    let a = r.in_tier("A");
    out.push(format!("## {} ({})", title("A"), a.len()));
    out.push(String::new());
    if a.is_empty() {
        out.push("None.".into());
    } else {
        let mut by_file: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
        for c in &a {
            by_file.entry(c.file.as_str()).or_default().push(c);
        }
        out.push("| Where | Kind | What | Last changed | Why it's dead |".into());
        out.push("|---|---|---|---|---|".into());
        for cs in by_file.values() {
            for c in cs {
                out.push(format!(
                    "| {} | {} | {} | {} | {} |",
                    where_(c),
                    c.kind,
                    name(c),
                    age(&r.evidence_of(c)),
                    esc(&c.reason)
                ));
            }
        }
    }
    out.push(String::new());

    // Tier B, with the question
    let b = r.in_tier("B");
    out.push(format!("## {} ({})", title("B"), b.len()));
    out.push(String::new());
    if b.is_empty() {
        out.push("None.".into());
    } else {
        out.push("| Where | Kind | What | Last changed | Question |".into());
        out.push("|---|---|---|---|---|".into());
        for c in &b {
            let reasons = r.assessments.get(&c.id()).map(|a| a.reasons.join("; ")).unwrap_or_default();
            out.push(format!(
                "| {} | {} | {} | {} | {} |",
                where_(c),
                c.kind,
                name(c),
                age(&r.evidence_of(c)),
                esc(&reasons)
            ));
        }
    }
    out.push(String::new());

    // Tier C: why, then the list folded
    let cs = r.in_tier("C");
    out.push(format!("## {} ({})", title("C"), cs.len()));
    out.push(String::new());
    if cs.is_empty() {
        out.push("None.".into());
    } else {
        let mut why: Vec<(String, usize)> = Vec::new();
        for c in &cs {
            let first = r.assessments.get(&c.id()).and_then(|a| a.reasons.first().cloned()).unwrap_or_default();
            let k = reason_kind(&first);
            match why.iter_mut().find(|(r, _)| *r == k) {
                Some(e) => e.1 += 1,
                None => why.push((k, 1)),
            }
        }
        why.sort_by_key(|w| std::cmp::Reverse(w.1));
        for (reason, n) in why {
            out.push(format!("- {n} × {reason}"));
        }
        out.push(String::new());
        out.push("<details><summary>All tier C candidates</summary>".into());
        out.push(String::new());
        out.push("| Where | Kind | What | Why kept |".into());
        out.push("|---|---|---|---|".into());
        for c in &cs {
            let first = r.assessments.get(&c.id()).and_then(|a| a.reasons.first().cloned()).unwrap_or_default();
            out.push(format!("| {} | {} | {} | {} |", where_(c), c.kind, name(c), esc(&first)));
        }
        out.push(String::new());
        out.push("</details>".into());
    }
    out.push(String::new());
    out.join("\n")
}
