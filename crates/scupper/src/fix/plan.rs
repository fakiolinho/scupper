//! Change sets: tier A candidates grouped into small, cohesive, reviewable units.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::candidate::Candidate;

/// Removal kinds the deterministic editor applies. Anything else ("none: ...") is skipped.
pub const REMOVABLE: &[&str] = &["file", "declaration", "export_keyword"];
pub const MAX_FILES: usize = 15;
pub const MAX_LINES: u64 = 300;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangeSet {
    pub name: String,
    pub language: String,
    pub area: String,
    pub candidates: Vec<Candidate>,
}

impl ChangeSet {
    pub fn files(&self) -> BTreeSet<&str> {
        self.candidates.iter().map(|c| c.file.as_str()).collect()
    }

    pub fn lines(&self) -> u64 {
        self.candidates.iter().map(|c| c.details.get("lines").and_then(Value::as_u64).unwrap_or(1)).sum()
    }
}

/// Why the deterministic editor won't remove this candidate, or `None` if it will.
pub fn removable(c: &Candidate) -> Option<String> {
    if c.kind == "dependency" || c.kind == "dev_dependency" {
        return Some("dependencies are never removed automatically".into());
    }
    let removal = c.details.get("removal").and_then(Value::as_str).unwrap_or("");
    if !REMOVABLE.contains(&removal) {
        let why = removal.trim_start_matches("none: ");
        return Some(if why.is_empty() { "the engine gave no removal span".into() } else { why.to_string() });
    }
    if removal == "declaration" && (c.details.get("start_byte").is_none() || c.details.get("end_byte").is_none()) {
        return Some("no byte span".into());
    }
    if removal == "export_keyword" && c.details.get("export_keyword_span").is_none_or(Value::is_null) {
        return Some("no `export` span".into());
    }
    None
}

fn area(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    let a = dirs.iter().take(2).copied().collect::<Vec<_>>().join("/");
    if a.is_empty() { ".".into() } else { a }
}

fn slug(text: &str) -> String {
    let s: String = text.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "root".into() } else { s }
}

/// Group by language and area (the first two directories), then split by size,
/// keeping each file's candidates together.
pub fn plan(candidates: &[Candidate], max_files: usize, max_lines: u64) -> Vec<ChangeSet> {
    let mut groups: BTreeMap<(String, String), Vec<Candidate>> = BTreeMap::new();
    for c in candidates {
        groups.entry((c.language.clone(), area(&c.file))).or_default().push(c.clone());
    }
    let mut sets = Vec::new();
    for ((lang, area), mut items) in groups {
        items.sort_by_key(|c| (c.file.clone(), c.line.unwrap_or(0)));
        let mut chunks: Vec<ChangeSet> =
            vec![ChangeSet { name: String::new(), language: lang.clone(), area: area.clone(), candidates: vec![] }];
        for c in items {
            let current = chunks.last().unwrap();
            let mut files = current.files();
            let new_file = !files.contains(c.file.as_str());
            files.insert(&c.file);
            let lines = current.lines() + c.details.get("lines").and_then(Value::as_u64).unwrap_or(1);
            if !current.candidates.is_empty() && new_file && (files.len() > max_files || lines > max_lines) {
                chunks.push(ChangeSet {
                    name: String::new(),
                    language: lang.clone(),
                    area: area.clone(),
                    candidates: vec![],
                });
            }
            chunks.last_mut().unwrap().candidates.push(c);
        }
        let n = chunks.len();
        for (i, chunk) in chunks.iter_mut().enumerate() {
            let suffix = if n > 1 { format!("-{}", i + 1) } else { String::new() };
            chunk.name = format!("{lang}-{}{suffix}", slug(&area));
        }
        sets.extend(chunks);
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn c(file: &str, lines: u64) -> Candidate {
        Candidate {
            language: "php".into(),
            kind: "method".into(),
            symbol: format!("{file}::m"),
            file: file.into(),
            line: Some(1),
            detector: "scupper".into(),
            reason: "r".into(),
            details: json!({"removal": "declaration", "start_byte": 0, "end_byte": 1, "lines": lines})
                .as_object()
                .cloned()
                .unwrap(),
        }
    }

    #[test]
    fn groups_by_area_and_splits_by_size_keeping_files_together() {
        let mut cands: Vec<Candidate> = (0..4).map(|i| c(&format!("app/Http/F{i}.php"), 100)).collect();
        cands.push(c("app/Http/F0.php", 100)); // same file as the first: stays with it
        cands.push(c("app/Models/User.php", 5));
        let sets = plan(&cands, 15, 300);
        let names: Vec<&str> = sets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["php-app-http-1", "php-app-http-2", "php-app-models"]);
        assert_eq!(sets[0].files().len(), 2); // F0 (twice) and F1
        assert_eq!(sets[0].candidates.len(), 3);
    }

    #[test]
    fn says_why_a_candidate_isnt_removable() {
        let mut dep = c("composer.json", 1);
        dep.kind = "dependency".into();
        assert!(removable(&dep).unwrap().contains("never removed automatically"));
        let mut shared = c("a.php", 1);
        shared.details.insert("removal".into(), json!("none: shares its statement with other declarations"));
        assert_eq!(removable(&shared).unwrap(), "shares its statement with other declarations");
        assert!(removable(&c("a.php", 1)).is_none());
    }
}
