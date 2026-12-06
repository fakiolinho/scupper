//! Which files belong to the project, and small tree-sitter helpers.

use std::path::Path;

use ignore::WalkBuilder;
use tree_sitter::Node;

/// A regex compiled once, on first use.
#[macro_export]
macro_rules! re {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("valid regex"));
        &*RE
    }};
}

/// Directories that are never the project's own code.
pub const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "vendor",
    ".venv",
    "venv",
    "env",
    ".env",
    "__pycache__",
    "site-packages",
    ".tox",
    ".nox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    "dist",
    "build",
    ".nuxt",
    ".output",
    ".next",
    ".svelte-kit",
    "coverage",
    "storage",
    ".idea",
    ".vscode",
    "public",
    ".cache",
    "target",
];

pub struct Files {
    /// Repository-relative paths, with `/` separators, sorted.
    pub paths: Vec<String>,
}

pub fn discover(root: &Path) -> Files {
    let mut paths = Vec::new();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .require_git(false)
        .filter_entry(|e| {
            !(e.file_type().is_some_and(|t| t.is_dir())
                && e.file_name().to_str().is_some_and(|n| SKIP_DIRS.contains(&n)))
        })
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file())
            && let Ok(rel) = entry.path().strip_prefix(root)
        {
            paths.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    paths.sort();
    Files { paths }
}

pub fn read(root: &Path, rel: &str) -> Option<String> {
    let data = std::fs::read(root.join(rel)).ok()?;
    if data.len() > 2_000_000 || data.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&data).into_owned())
}

/// `a/b/../c` -> `a/c`, without touching the file system.
pub fn normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

pub fn parent_dir(rel: &str) -> String {
    match rel.rfind('/') {
        Some(i) => rel[..i].to_string(),
        None => String::new(),
    }
}

pub fn join(dir: &str, rel: &str) -> String {
    if dir.is_empty() { normalize(rel) } else { normalize(&format!("{dir}/{rel}")) }
}

pub fn text<'s>(node: Node, src: &'s str) -> &'s str {
    &src[node.start_byte()..node.end_byte()]
}

pub fn field<'t>(node: Node<'t>, name: &str) -> Option<Node<'t>> {
    node.child_by_field_name(name)
}

pub fn named_children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// The text of a string literal without its quotes.
pub fn string_value(node: Node, src: &str) -> String {
    let t = text(node, src);
    let t = t.trim();
    let bytes = t.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'\'' | b'"' | b'`') && bytes[bytes.len() - 1] == bytes[0] {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

pub fn line(node: Node) -> usize {
    node.start_position().row + 1
}

pub fn end_line(node: Node) -> usize {
    node.end_position().row + 1
}

pub fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel).exists()
}

/// A simple glob: `*` within a path segment, `**` across segments, `{a,b}` alternatives.
pub fn glob_to_regex(pattern: &str) -> String {
    let mut re = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                re.push_str(".*");
                i += 1;
                if chars.get(i + 1) == Some(&'/') {
                    i += 1;
                }
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' => re.push('('),
            '}' => re.push(')'),
            ',' => re.push('|'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    re
}

/// Is this a test file (a test, a fixture, a stub)? By the usual directory and name conventions.
pub fn is_test_path(path: &str) -> bool {
    crate::re!(r"(^|/)(tests?|__tests__|specs?)/|(Test|_test|\.test|\.spec)\.[A-Za-z]+$|(^|/)test_[^/]*\.py$")
        .is_match(path)
}
