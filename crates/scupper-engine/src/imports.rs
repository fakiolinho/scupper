//! Import statements none of whose names a file uses: what a removal leaves behind.
//!
//! Conservative on purpose: a name counts as used if the word appears anywhere
//! else in the file (code, comments, strings, templates, docblocks). Only whole
//! statements are reported, never single names inside a statement.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Value, json};
use tree_sitter::{Node, Parser};

use crate::walk::{self, field, named_children, text};

struct Statement {
    start: usize,
    end: usize,
    line: usize,
    bindings: Vec<String>,
}

pub fn unused_imports(root: &Path, files: &[String]) -> Value {
    let mut out = Vec::new();
    for rel in files {
        let Some(src) = walk::read(root, rel) else { continue };
        let statements = if crate::lang::ts::is_source(rel) {
            ts_imports(rel, &src)
        } else if crate::lang::php::is_source(rel) {
            php_imports(&src)
        } else if crate::lang::py::is_source(rel) {
            py_imports(&src)
        } else {
            Vec::new()
        };
        if statements.is_empty() {
            continue;
        }
        // Every word outside import statements.
        let mut masked = src.clone();
        for s in &statements {
            masked.replace_range(s.start..s.end, &" ".repeat(s.end - s.start));
        }
        let php = crate::lang::php::is_source(rel);
        let mut words: HashSet<String> = crate::re!(r"[A-Za-z_$][\w$]*")
            .find_iter(&masked)
            .map(|m| if php { m.as_str().to_lowercase() } else { m.as_str().to_string() })
            .collect();
        // Vue/Svelte templates use components as kebab-case tags.
        for c in crate::re!(r"</?([a-z][a-z0-9]*(?:-[a-z0-9]+)+)").captures_iter(&masked) {
            words.insert(
                c[1].split('-')
                    .map(|w| {
                        let mut ch = w.chars();
                        ch.next().map(|f| f.to_ascii_uppercase().to_string() + ch.as_str()).unwrap_or_default()
                    })
                    .collect(),
            );
        }
        for s in statements {
            let key = |b: &String| if php { b.to_lowercase() } else { b.clone() };
            if !s.bindings.is_empty() && s.bindings.iter().all(|b| !words.contains(&key(b))) {
                out.push(json!({
                    "file": rel,
                    "start_byte": s.start,
                    "end_byte": s.end,
                    "line": s.line,
                    "bindings": s.bindings,
                }));
            }
        }
    }
    json!({ "unused_imports": out })
}

fn parse(lang: tree_sitter::Language, src: &str) -> Option<tree_sitter::Tree> {
    let mut p = Parser::new();
    p.set_language(&lang).ok()?;
    p.parse(src, None)
}

fn ts_imports(rel: &str, src: &str) -> Vec<Statement> {
    let mut out = Vec::new();
    let blocks: Vec<(usize, String, Option<String>)> = if rel.ends_with(".vue") || rel.ends_with(".svelte") {
        crate::re!(r#"(?s)<script\b([^>]*)>(.*?)</script>"#)
            .captures_iter(src)
            .map(|c| {
                let lang = crate::re!(r#"\blang\s*=\s*["']([a-z]+)["']"#).captures(&c[1]).map(|l| l[1].to_string());
                (c.get(2).unwrap().start(), c[2].to_string(), lang)
            })
            .collect()
    } else {
        vec![(0, src.to_string(), None)]
    };
    for (offset, code, lang) in blocks {
        let language: tree_sitter::Language = match lang.as_deref() {
            Some("ts") => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Some("tsx") => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Some(_) => tree_sitter_javascript::LANGUAGE.into(),
            None if rel.ends_with(".tsx") => tree_sitter_typescript::LANGUAGE_TSX.into(),
            None if rel.ends_with(".ts") || rel.ends_with(".mts") || rel.ends_with(".cts") => {
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
            }
            None => tree_sitter_javascript::LANGUAGE.into(),
        };
        let Some(tree) = parse(language, &code) else { continue };
        for stmt in named_children(tree.root_node()).into_iter().filter(|n| n.kind() == "import_statement") {
            let mut bindings = Vec::new();
            for clause in named_children(stmt).into_iter().filter(|c| c.kind() == "import_clause") {
                for part in named_children(clause) {
                    match part.kind() {
                        "identifier" => bindings.push(text(part, &code).to_string()),
                        "namespace_import" => {
                            if let Some(id) = named_children(part).last() {
                                bindings.push(text(*id, &code).to_string());
                            }
                        }
                        "named_imports" => {
                            for spec in named_children(part).into_iter().filter(|s| s.kind() == "import_specifier") {
                                let local = field(spec, "alias").or_else(|| field(spec, "name"));
                                if let Some(l) = local {
                                    bindings.push(text(l, &code).to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            out.push(statement(stmt, offset, src, bindings));
        }
    }
    out
}

fn php_imports(src: &str) -> Vec<Statement> {
    let Some(tree) = parse(tree_sitter_php::LANGUAGE_PHP.into(), src) else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        if n.kind() == "namespace_use_declaration" {
            let mut bindings = Vec::new();
            let mut clauses: Vec<Node> = Vec::new();
            for c in named_children(n) {
                match c.kind() {
                    "namespace_use_clause" => clauses.push(c),
                    "namespace_use_group" => {
                        clauses.extend(named_children(c).into_iter().filter(|x| x.kind() == "namespace_use_clause"))
                    }
                    _ => {}
                }
            }
            for c in clauses {
                let alias = field(c, "alias").map(|a| text(a, src).to_string());
                let name = named_children(c)
                    .into_iter()
                    .find(|p| matches!(p.kind(), "qualified_name" | "name" | "namespace_name"))
                    .map(|p| text(p, src).rsplit('\\').next().unwrap_or("").to_string());
                if let Some(b) = alias.or(name) {
                    bindings.push(b);
                }
            }
            out.push(statement(n, 0, src, bindings));
            continue;
        }
        if matches!(n.kind(), "program" | "namespace_definition" | "compound_statement") {
            for c in named_children(n) {
                stack.push(c);
            }
        }
    }
    out
}

fn py_imports(src: &str) -> Vec<Statement> {
    let Some(tree) = parse(tree_sitter_python::LANGUAGE.into(), src) else { return Vec::new() };
    let mut out = Vec::new();
    for stmt in named_children(tree.root_node()) {
        let mut bindings = Vec::new();
        match stmt.kind() {
            "import_statement" => {
                for c in named_children(stmt) {
                    match c.kind() {
                        "dotted_name" => bindings.push(text(c, src).split('.').next().unwrap_or("").to_string()),
                        "aliased_import" => {
                            if let Some(a) = field(c, "alias") {
                                bindings.push(text(a, src).to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            "import_from_statement" => {
                let module = field(stmt, "module_name").map(|m| text(m, src).to_string()).unwrap_or_default();
                if module == "__future__" || named_children(stmt).iter().any(|c| c.kind() == "wildcard_import") {
                    continue;
                }
                let module_id = field(stmt, "module_name").map(|m| m.id());
                for c in named_children(stmt) {
                    if Some(c.id()) == module_id {
                        continue;
                    }
                    match c.kind() {
                        "dotted_name" => bindings.push(text(c, src).to_string()),
                        "aliased_import" => {
                            if let Some(a) = field(c, "alias") {
                                bindings.push(text(a, src).to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => continue,
        }
        out.push(statement(stmt, 0, src, bindings));
    }
    out
}

fn statement(node: Node, offset: usize, src: &str, bindings: Vec<String>) -> Statement {
    let start = node.start_byte() + offset;
    Statement { start, end: node.end_byte() + offset, line: src[..start].matches('\n').count() + 1, bindings }
}
