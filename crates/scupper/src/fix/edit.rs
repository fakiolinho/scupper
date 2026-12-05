//! The deterministic editor: removes candidates from a checkout, and only removes.
//!
//! Every edit deletes bytes the engine located: a file, a declaration with its
//! comment block, an `export` keyword, an import the removal orphaned.
//! [`check_deletion_only`] proves it: every edited file's new content must be a
//! subsequence of its old content. Anything else is refused.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_json::{Value, json};

use crate::candidate::Candidate;

#[derive(Debug, Default)]
pub struct EditResult {
    pub removed: Vec<Candidate>,
    pub skipped: Vec<(Candidate, String)>,
    pub deleted_files: Vec<String>,
    pub changed_files: Vec<String>,
    pub imports_removed: Vec<Value>,
}

impl EditResult {
    pub fn to_json(&self) -> Value {
        json!({
            "removed": self.removed.iter().map(Candidate::id).collect::<Vec<_>>(),
            "skipped": self.skipped.iter().map(|(c, why)| json!({"id": c.id(), "symbol": c.symbol, "why": why})).collect::<Vec<_>>(),
            "deleted_files": self.deleted_files,
            "changed_files": self.changed_files,
            "imports_removed": self.imports_removed,
        })
    }
}

fn line_start(text: &[u8], pos: usize) -> usize {
    text[..pos].iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0)
}

/// Just past the newline ending the line that contains `pos`.
fn line_end(text: &[u8], pos: usize) -> usize {
    text[pos..].iter().position(|&b| b == b'\n').map(|i| pos + i + 1).unwrap_or(text.len())
}

fn blank(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_whitespace)
}

fn trimmed(b: &[u8]) -> &[u8] {
    b.trim_ascii()
}

/// Grow a declaration's span to whole lines, its comment/decorator block, and one surrounding blank line.
pub fn expand(text: &[u8], mut start: usize, mut end: usize) -> (usize, usize) {
    let ls = line_start(text, start);
    if blank(&text[ls..start]) {
        start = ls;
        // Comment, docblock, decorator and attribute lines directly above.
        while start > 0 {
            let prev = line_start(text, start - 1);
            let line = trimmed(&text[prev..start - 1]);
            let comment = [b"//".as_slice(), b"#", b"/*", b"*", b"@"].iter().any(|p| line.starts_with(p));
            if !line.is_empty() && comment && !line.starts_with(b"#!") {
                start = prev;
            } else {
                break;
            }
        }
    }
    if end < text.len() {
        let le = line_end(text, end);
        let tail = trimmed(&text[end..le]);
        if tail.is_empty() || tail == b";" || tail == b"," {
            end = le;
        }
    }
    if start != line_start(text, start) {
        return (start, end); // a mid-line span: no line tidying
    }
    // Blank lines on both sides of the removal meet: keep as many as the larger side, not the sum.
    let mut above = start;
    let mut blanks_before = 0;
    while above > 0 {
        let prev = line_start(text, above - 1);
        if !blank(&text[prev..above]) {
            break;
        }
        above = prev;
        blanks_before += 1;
    }
    let mut below = end;
    let mut blanks_after = 0;
    while below < text.len() {
        let next = line_end(text, below);
        if !blank(&text[below..next]) {
            break;
        }
        below = next;
        blanks_after += 1;
    }
    let next_line = trimmed(&text[below..line_end(text, below.min(text.len()))]);
    if below >= text.len() || next_line.starts_with(b"}") || next_line.starts_with(b")") || next_line.starts_with(b"]")
    {
        // Nothing but a closing bracket (or the end of the file) follows: no blank lines before it.
        (above, below)
    } else if start == 0 {
        (start, below)
    } else {
        let mut keep_end = end;
        for _ in 0..blanks_before.min(blanks_after) {
            keep_end = line_end(text, keep_end);
        }
        (start, keep_end)
    }
}

fn merge(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, e) in ranges {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

pub fn delete(text: &[u8], ranges: Vec<(usize, usize)>) -> Vec<u8> {
    let mut out = text.to_vec();
    for (s, e) in merge(ranges).into_iter().rev() {
        out.drain(s.min(out.len())..e.min(out.len()));
    }
    out
}

pub fn is_subsequence(new: &[u8], old: &[u8]) -> bool {
    let mut it = old.iter();
    new.iter().all(|b| it.any(|o| o == b))
}

/// Refuse anything but deletions: the new content must be a subsequence of the old.
pub fn check_deletion_only(old: &[u8], new: &[u8]) -> Result<(), String> {
    if new.len() > old.len() || !is_subsequence(new, old) {
        return Err("the edit would add or change text, not only delete it".into());
    }
    Ok(())
}

fn unused_imports(checkout: &Path, files: &[String]) -> Vec<Value> {
    let present: Vec<String> = files.iter().filter(|f| checkout.join(f).is_file()).cloned().collect();
    if present.is_empty() {
        return Vec::new();
    }
    scupper_engine::unused_imports(checkout, &present)["unused_imports"].as_array().cloned().unwrap_or_default()
}

fn key(u: &Value) -> (String, u64) {
    (u["file"].as_str().unwrap_or("").to_string(), u["line"].as_u64().unwrap_or(0))
}

/// Remove `candidates` from `checkout`. Every edit is checked to be a pure deletion.
pub fn apply(checkout: &Path, candidates: &[Candidate]) -> Result<EditResult, String> {
    let mut result = EditResult::default();
    let mut by_file: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    for c in candidates {
        by_file.entry(c.file.clone()).or_default().push(c.clone());
    }
    let edited: Vec<String> =
        by_file.iter().filter(|(_, cs)| !cs.iter().any(|c| c.kind == "file")).map(|(f, _)| f.clone()).collect();
    let before: HashSet<(String, u64)> = unused_imports(checkout, &edited).iter().map(key).collect();

    for (rel, cs) in by_file {
        let path = checkout.join(&rel);
        if !path.is_file() {
            result.skipped.extend(cs.into_iter().map(|c| (c, "the file isn't in the checkout".to_string())));
            continue;
        }
        if cs.iter().any(|c| c.kind == "file") {
            std::fs::remove_file(&path).map_err(|e| format!("can't delete {rel}: {e}"))?;
            result.deleted_files.push(rel);
            result.removed.extend(cs);
            continue;
        }
        let old = std::fs::read(&path).map_err(|e| format!("can't read {rel}: {e}"))?;
        let mut ranges = Vec::new();
        for c in cs {
            if c.details.get("removal").and_then(Value::as_str) == Some("export_keyword") {
                let span = c.details["export_keyword_span"].as_array().cloned().unwrap_or_default();
                let (s, e) = (
                    span.first().and_then(Value::as_u64).unwrap_or(0) as usize,
                    span.get(1).and_then(Value::as_u64).unwrap_or(0) as usize,
                );
                if e > old.len() || !old[s..e].starts_with(b"export") {
                    result.skipped.push((c, "the `export` keyword isn't where the engine said".into()));
                    continue;
                }
                ranges.push((s, e));
            } else {
                let s = c.detail_u64("start_byte").unwrap_or(0) as usize;
                let e = c.detail_u64("end_byte").unwrap_or(0) as usize;
                if e > old.len() || s >= e {
                    result.skipped.push((c, "the span doesn't fit the file".into()));
                    continue;
                }
                ranges.push(expand(&old, s, e));
            }
            result.removed.push(c);
        }
        if ranges.is_empty() {
            continue;
        }
        let new = delete(&old, ranges);
        check_deletion_only(&old, &new)?;
        std::fs::write(&path, &new).map_err(|e| format!("can't write {rel}: {e}"))?;
        result.changed_files.push(rel);
    }

    // Imports only the removed code used.
    let after = unused_imports(checkout, &result.changed_files);
    let mut by_import_file: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for u in after.into_iter().filter(|u| !before.contains(&key(u))) {
        by_import_file.entry(u["file"].as_str().unwrap_or("").to_string()).or_default().push(u);
    }
    for (rel, us) in by_import_file {
        let path = checkout.join(&rel);
        let old = std::fs::read(&path).map_err(|e| format!("can't read {rel}: {e}"))?;
        let ranges = us
            .iter()
            .map(|u| {
                expand(
                    &old,
                    u["start_byte"].as_u64().unwrap_or(0) as usize,
                    u["end_byte"].as_u64().unwrap_or(0) as usize,
                )
            })
            .collect();
        let new = delete(&old, ranges);
        check_deletion_only(&old, &new)?;
        std::fs::write(&path, &new).map_err(|e| format!("can't write {rel}: {e}"))?;
        for u in us {
            result.imports_removed.push(json!({"file": rel, "line": u["line"], "names": u["bindings"]}));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, needle: &str) -> String {
        let s = text.find(needle).unwrap();
        let (a, b) = expand(text.as_bytes(), s, s + needle.len());
        String::from_utf8(delete(text.as_bytes(), vec![(a, b)])).unwrap()
    }

    #[test]
    fn removes_a_declaration_with_its_docblock_and_keeps_blank_lines_tidy() {
        let php = "<?php\nclass A\n{\n    public function a() {}\n\n    /**\n     * Old.\n     */\n    public function b() {}\n}\n";
        assert_eq!(cut(php, "public function b() {}"), "<?php\nclass A\n{\n    public function a() {}\n}\n");
        let py = "def a():\n    pass\n\n\ndef b():\n    pass\n\n\ndef c():\n    pass\n";
        assert_eq!(cut(py, "def b():\n    pass"), "def a():\n    pass\n\n\ndef c():\n    pass\n");
        let tail = "def a():\n    pass\n\n\n@decorated\ndef b():\n    pass\n";
        assert_eq!(cut(tail, "def b():\n    pass"), "def a():\n    pass\n");
        let ts = "import x from 'x';\n\n// helper\nexport function f() {}\n\nexport const g = 1;\n";
        assert_eq!(cut(ts, "export function f() {}"), "import x from 'x';\n\nexport const g = 1;\n");
    }

    #[test]
    fn only_deletions_pass_the_check() {
        assert!(check_deletion_only(b"export const a = 1;", b"const a = 1;").is_ok());
        assert!(check_deletion_only(b"abc", b"ac").is_ok());
        assert!(check_deletion_only(b"abc", b"abd").is_err());
        assert!(check_deletion_only(b"abc", b"abcd").is_err());
        assert!(check_deletion_only(b"abc", b"cab").is_err());
    }

    #[test]
    fn apply_removes_files_declarations_export_keywords_and_orphaned_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/dead.ts"), "export const dead = 1;\n").unwrap();
        let lib = "import { pad } from './pad';\nimport { keep } from './keep';\n\nexport function old() {\n  return pad('x');\n}\n\nexport const SEP = '-';\nexport function live() {\n  return keep(SEP);\n}\n";
        std::fs::write(root.join("src/lib.ts"), lib).unwrap();
        let mk = |kind: &str, symbol: &str, file: &str, details: Value| Candidate {
            language: "ts".into(),
            kind: kind.into(),
            symbol: symbol.into(),
            file: file.into(),
            line: Some(1),
            detector: "scupper".into(),
            reason: "r".into(),
            details: details.as_object().cloned().unwrap_or_default(),
        };
        let old_start = lib.find("export function old").unwrap();
        let old_end = lib.find("}\n\nexport const SEP").unwrap() + 1;
        let sep = lib.find("export const SEP").unwrap();
        let cands = vec![
            mk("file", "src/dead.ts", "src/dead.ts", json!({"removal": "file"})),
            mk(
                "export",
                "src/lib.ts#old",
                "src/lib.ts",
                json!({"removal": "declaration", "start_byte": old_start, "end_byte": old_end}),
            ),
            mk(
                "export",
                "src/lib.ts#SEP",
                "src/lib.ts",
                json!({"removal": "export_keyword", "export_keyword_span": [sep, sep + 7]}),
            ),
        ];
        let r = apply(root, &cands).unwrap();
        assert_eq!(r.removed.len(), 3);
        assert!(!root.join("src/dead.ts").exists());
        let after = std::fs::read_to_string(root.join("src/lib.ts")).unwrap();
        assert_eq!(
            after,
            "import { keep } from './keep';\n\nconst SEP = '-';\nexport function live() {\n  return keep(SEP);\n}\n"
        );
        assert_eq!(r.imports_removed.len(), 1); // `pad` was only used by `old`
    }
}
