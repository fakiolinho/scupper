//! Text search over the repository: Meta SCARF's "grep safety net".
//!
//! The engine resolves references through each language's semantics. Code is
//! also reached in ways it can't see: a class name in a config string, a file
//! path in a framework config, a component loaded by a glob. If a candidate's
//! name appears in the text of *another* live file, it isn't safe to delete
//! without a person looking. A false hit only costs recall; a missed hit could
//! cost an incident.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use regex::Regex;
use serde_json::{Value, json};

const MAX_FILE_BYTES: u64 = 2_000_000;
/// Lockfiles list every package; they're never references.
const SKIP_NAMES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
    "composer.lock",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "pdm.lock",
];
const SKIP_DIRS: &[&str] =
    &[".git", "node_modules", "vendor", ".nuxt", ".next", ".output", "dist", "build", "coverage", ".idea"];
/// Prose: a README naming a file doesn't load it.
const DOC_EXT: &[&str] = &["md", "mdx", "txt", "rst", "adoc"];
const BINARY_EXT: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "svgz", "pdf", "zip", "gz", "woff", "woff2", "ttf", "eot", "otf",
    "mp4", "mp3", "webm", "avif", "jar", "phar", "so", "dylib",
];
const GENERIC_STEMS: &[&str] =
    &["index", "main", "mod", "types", "type", "utils", "util", "helpers", "constants", "config"];

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub file: String,
    pub line: usize,
    pub text: String,
}

impl Hit {
    pub fn to_json(&self) -> Value {
        json!({ "file": self.file, "line": self.line, "text": self.text })
    }
}

/// One alternative of a pattern: a regex, plus characters that must not
/// come right before or after a match (what lookarounds would say).
pub struct Alt {
    re: Regex,
    not_before: Option<fn(char) -> bool>,
    not_after: Option<fn(char) -> bool>,
}

/// Everything that would reveal a reference: alternatives and prefilter substrings.
pub struct Pattern {
    pub alts: Vec<Alt>,
    pub prefilter: Vec<String>,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn ident_char(c: char) -> bool {
    word_char(c) || c == '$'
}
fn file_char(c: char) -> bool {
    ident_char(c) || c == '-'
}
fn dep_before(c: char) -> bool {
    word_char(c) || matches!(c, '@' | '/' | '.' | '-')
}
fn dep_after(c: char) -> bool {
    word_char(c) || c == '-'
}
fn py_mod_before(c: char) -> bool {
    word_char(c) || c == '.'
}
fn php_name_before(c: char) -> bool {
    word_char(c) || c == '\\'
}

impl Alt {
    fn new(re: &str, not_before: Option<fn(char) -> bool>, not_after: Option<fn(char) -> bool>) -> Alt {
        Alt { re: Regex::new(re).expect("valid pattern"), not_before, not_after }
    }

    fn plain(re: &str) -> Alt {
        Alt::new(re, None, None)
    }

    /// Does `text` contain a match (respecting the boundaries)?
    #[cfg(test)]
    pub fn matches_any(&self, text: &str) -> bool {
        self.matches(text).next().is_some()
    }

    fn matches<'t>(&'t self, text: &'t str) -> impl Iterator<Item = usize> + 't {
        self.re.find_iter(text).filter_map(move |m| {
            let before = text[..m.start()].chars().next_back();
            let after = text[m.end()..].chars().next();
            if before.is_some_and(|c| self.not_before.is_some_and(|f| f(c)))
                || after.is_some_and(|c| self.not_after.is_some_and(|f| f(c)))
            {
                None
            } else {
                Some(m.start())
            }
        })
    }
}

fn esc(s: &str) -> String {
    regex::escape(s)
}

/// A name as a whole identifier (not part of a longer one).
fn word(name: &str) -> Alt {
    Alt::new(&esc(name), Some(ident_char), Some(ident_char))
}

/// How other code would name this file: its stem, `parent/stem`, the file name.
pub fn file_needles(path: &str) -> Vec<String> {
    let p = Path::new(path);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    let raw_stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let stem = if ext == "scss" || ext == "sass" { raw_stem.trim_start_matches('_') } else { raw_stem };
    let parent = p.parent().and_then(|d| d.file_name()).and_then(|d| d.to_str()).unwrap_or("");
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(path);
    let mut out: Vec<String> = Vec::new();
    let generic = GENERIC_STEMS.contains(&stem);
    if !generic && stem.chars().count() >= 3 {
        out.push(stem.to_string());
    }
    if !parent.is_empty() {
        out.push(format!("{parent}/{stem}"));
        if generic {
            out.push(parent.to_string());
        }
    }
    out.push(name.to_string());
    let mut seen = HashSet::new();
    out.retain(|n| seen.insert(n.clone()));
    out
}

/// A PHP file's classes, named the way code names a class: by FQN, by
/// `Namespace\Class`, or by short name in a code position (`new X`, `X::`).
fn php_class_file(declares: &[String]) -> Option<Pattern> {
    let mut alts = Vec::new();
    let mut pre = Vec::new();
    for fqn in declares {
        let parts: Vec<&str> = fqn.split('\\').collect();
        let short = *parts.last()?;
        let mut variants = vec![parts.join("\\"), parts.join("\\\\")];
        if parts.len() > 1 {
            variants.push(parts[parts.len() - 2..].join("\\"));
        }
        for v in variants {
            if v != short {
                alts.push(Alt::new(&esc(&v), Some(php_name_before), Some(word_char)));
            }
        }
        let s = esc(short);
        alts.push(Alt::plain(&format!(
            r#"(?:\bnew\s+|\bextends\s+|\bimplements\s+|\binstanceof\s+|\buse\s+)\\?{s}\b|\b{s}::|['"]{s}['"@]"#
        )));
        pre.push(short.to_string());
    }
    (!alts.is_empty()).then_some(Pattern { alts, prefilter: pre })
}

/// The pattern that would reveal a reference the engine missed.
pub fn pattern_for(kind: &str, language: &str, symbol: &str, file: &str, declares: &[String]) -> Option<Pattern> {
    let one = |alts: Vec<Alt>, pre: Vec<String>| Some(Pattern { alts, prefilter: pre });
    if kind == "file" && language == "php" && !declares.is_empty() {
        return php_class_file(declares);
    }
    if kind == "file" && language == "py" {
        let stem = Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let module = file.trim_end_matches(".py").trim_start_matches("src/").replace('/', ".");
        let mut needles = vec![module];
        if !GENERIC_STEMS.contains(&stem) && stem != "__init__" {
            needles.push(stem.to_string());
        }
        let alts = needles.iter().map(|n| Alt::new(&esc(n), Some(py_mod_before), Some(word_char))).collect();
        return one(alts, needles);
    }
    if kind == "file" {
        let needles = file_needles(file);
        let alts = needles.iter().map(|n| Alt::new(&esc(n), Some(file_char), Some(file_char))).collect();
        return one(alts, needles);
    }
    if kind == "dependency" || kind == "dev_dependency" {
        return one(vec![Alt::new(&esc(symbol), Some(dep_before), Some(dep_after))], vec![symbol.to_string()]);
    }
    let q = |n: &str| Alt::plain(&format!(r#"['"]{}['"]"#, esc(n)));
    if language == "py" {
        let name = symbol.rsplit('#').next().unwrap_or(symbol).rsplit('.').next().unwrap_or(symbol);
        if kind == "method" {
            return one(
                vec![Alt::new(&format!(r"\.{}", esc(name)), None, Some(word_char)), q(name)],
                vec![name.into()],
            );
        }
        return one(vec![word(name)], vec![name.into()]);
    }
    if language == "ts" {
        let name = symbol.split_once('#').map(|(_, n)| n).unwrap_or(symbol);
        if let Some((_, last)) = name.rsplit_once('.') {
            // enum or namespace member: Colour.Old, or 'Old'
            return one(
                vec![Alt::new(&esc(name), None, Some(ident_char)), Alt::plain(&format!(r#"['"`]{}['"`]"#, esc(last)))],
                vec![name.into(), last.into()],
            );
        }
        return one(vec![word(name)], vec![name.into()]);
    }
    // PHP members: Class::member
    let member = symbol.rsplit("::").next().unwrap_or(symbol);
    match kind {
        // `->name` without parentheses too: Eloquent relationships and accessors are read as properties.
        "method" => one(
            vec![
                Alt::new(&format!(r"(?:->|::)\s*{}", esc(member)), None, Some(word_char)),
                q(member),
                Alt::plain(&format!(r#"@{}['"]"#, esc(member))),
            ],
            vec![member.into()],
        ),
        "property" => {
            let name = member.trim_start_matches('$');
            one(
                vec![Alt::new(&format!(r"(?:->|::\$)\s*{}", esc(name)), None, Some(word_char)), q(name)],
                vec![name.into()],
            )
        }
        _ => one(vec![Alt::new(&format!("::{}", esc(member)), None, Some(word_char)), q(member)], vec![member.into()]),
    }
}

/// Every text file of the repository, loaded once and searched many times.
pub struct TextIndex {
    pub files: Vec<(String, String)>,
}

fn tracked_files(root: &Path) -> Vec<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output();
    match out {
        Ok(o) if o.status.success() => {
            String::from_utf8_lossy(&o.stdout).split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
        }
        _ => scupper_engine::walk::discover(root).paths,
    }
}

impl TextIndex {
    pub fn new(root: &Path) -> TextIndex {
        let mut files = Vec::new();
        for rel in tracked_files(root) {
            let p = Path::new(&rel);
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if SKIP_NAMES.contains(&name)
                || p.parent().is_some_and(|d| d.iter().any(|c| SKIP_DIRS.contains(&c.to_str().unwrap_or(""))))
                || BINARY_EXT.contains(&ext.as_str())
                || DOC_EXT.contains(&ext.as_str())
            {
                continue;
            }
            let full = root.join(&rel);
            let Ok(meta) = std::fs::metadata(&full) else { continue };
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(data) = std::fs::read(&full) else { continue };
            if data.iter().take(8192).any(|&b| b == 0) {
                continue;
            }
            files.push((rel, String::from_utf8_lossy(&data).into_owned()));
        }
        TextIndex { files }
    }

    /// Hits outside `exclude` (only in files ending with `suffix`, if given): the first `limit` and the total.
    pub fn search(
        &self,
        pattern: &Pattern,
        exclude: &HashSet<String>,
        suffix: Option<&str>,
        limit: usize,
    ) -> (Vec<Hit>, usize) {
        self.search_ignoring(pattern, exclude, &HashSet::new(), suffix, limit)
    }

    /// Like `search`, but matches on the `file:line`s in `ignore` don't count
    /// (the engine showed they're accesses to other classes' members).
    pub fn search_ignoring(
        &self,
        pattern: &Pattern,
        exclude: &HashSet<String>,
        ignore: &HashSet<String>,
        suffix: Option<&str>,
        limit: usize,
    ) -> (Vec<Hit>, usize) {
        let mut hits = Vec::new();
        let mut total = 0;
        for (rel, text) in &self.files {
            if exclude.contains(rel)
                || suffix.is_some_and(|s| !rel.ends_with(s))
                || !pattern.prefilter.iter().any(|p| text.contains(p.as_str()))
            {
                continue;
            }
            for alt in &pattern.alts {
                for start in alt.matches(text) {
                    if !ignore.is_empty() {
                        let line = text[..start].matches('\n').count() + 1;
                        if ignore.contains(&format!("{rel}:{line}")) {
                            continue;
                        }
                    }
                    total += 1;
                    if hits.len() < limit {
                        let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
                        let line_end = text[start..].find('\n').map(|i| start + i).unwrap_or(text.len());
                        let line_text: String = text[line_start..line_end].trim().chars().take(200).collect();
                        hits.push(Hit {
                            file: rel.clone(),
                            line: text[..start].matches('\n').count() + 1,
                            text: line_text,
                        });
                    }
                }
            }
        }
        (hits, total)
    }

    pub fn text_of(&self, rel: &str) -> Option<&str> {
        self.files.iter().find(|(f, _)| f == rel).map(|(_, t)| t.as_str())
    }

    pub fn lines_after(&self, rel: &str, number: usize, count: usize) -> Vec<&str> {
        self.text_of(rel).map(|t| t.lines().skip(number.saturating_sub(1)).take(count).collect()).unwrap_or_default()
    }

    /// The comment, docblock and attribute lines directly above line `number`.
    pub fn comment_above(&self, rel: &str, number: usize) -> Vec<&str> {
        let Some(text) = self.text_of(rel) else { return Vec::new() };
        let lines: Vec<&str> = text.lines().collect();
        let mut out = Vec::new();
        let mut i = number.saturating_sub(1).min(lines.len());
        while i > 0 {
            i -= 1;
            let s = lines[i].trim();
            if !(s.starts_with("//")
                || s.starts_with('#')
                || s.starts_with("/*")
                || s.starts_with('*')
                || s.starts_with('@'))
            {
                break;
            }
            out.push(s);
        }
        out
    }
}

/// `$name` in Blade views, for public properties that become view variables.
pub fn blade_variable(name: &str) -> Pattern {
    Pattern { alts: vec![Alt::new(&format!(r"\${}", esc(name)), None, Some(word_char))], prefilter: vec![name.into()] }
}
