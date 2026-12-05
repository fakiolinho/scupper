//! TypeScript and JavaScript (including Vue and Svelte single-file components).

use std::collections::HashSet;
use std::path::Path;

use regex::Regex;
use serde_json::Value;
use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::walk::{self, Files, field, line, named_children, string_value, text};

pub const EXTENSIONS: &[&str] = &[".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".vue", ".svelte"];

pub fn is_source(path: &str) -> bool {
    EXTENSIONS.iter().any(|e| path.ends_with(e))
}

/// What we know about the project from package.json and tsconfig.
pub struct Project {
    pub pkg: Value,
    pub deps: HashSet<String>,
    /// (prefix, directory) aliases, longest prefix first: `@/` -> `src`, from tsconfig `paths` and frameworks.
    aliases: Vec<(String, Vec<String>)>,
    base_url: Option<String>,
    pub nuxt: bool,
    pub next: bool,
    pub src_dir: String,
}

fn read_json_loose(root: &Path, rel: &str) -> Option<Value> {
    let text = walk::read(root, rel)?;
    // tsconfig allows comments and trailing commas.
    let no_block = crate::re!(r"(?s)/\*.*?\*/").replace_all(&text, "");
    let no_line = crate::re!(r#"(?m)^((?:[^"\n]|"(?:[^"\\\n]|\\.)*")*?)//.*$"#).replace_all(&no_block, "$1");
    let no_trailing = crate::re!(r",(\s*[}\]])").replace_all(&no_line, "$1");
    serde_json::from_str(&no_trailing).ok()
}

impl Project {
    pub fn load(root: &Path) -> Self {
        let pkg = read_json_loose(root, "package.json").unwrap_or(Value::Null);
        let mut deps = HashSet::new();
        for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
            if let Some(obj) = pkg.get(key).and_then(|v| v.as_object()) {
                deps.extend(obj.keys().cloned());
            }
        }
        let nuxt = deps.contains("nuxt") || deps.contains("nuxt3");
        let next = deps.contains("next");
        let nuxt4 = nuxt && walk::exists(root, "app") && !walk::exists(root, "pages");
        let src_dir = if nuxt4 {
            "app".to_string()
        } else if nuxt {
            String::new()
        } else if walk::exists(root, "src") {
            "src".to_string()
        } else {
            String::new()
        };
        let mut aliases: Vec<(String, Vec<String>)> = Vec::new();
        let mut base_url = None;
        for cfg in ["tsconfig.json", "jsconfig.json", "tsconfig.app.json"] {
            let Some(json) = read_json_loose(root, cfg) else { continue };
            let opts = json.get("compilerOptions");
            let base = opts.and_then(|o| o.get("baseUrl")).and_then(|b| b.as_str()).map(walk::normalize);
            if let Some(paths) = opts.and_then(|o| o.get("paths")).and_then(|p| p.as_object()) {
                for (pattern, targets) in paths {
                    let prefix = pattern.trim_end_matches('*').to_string();
                    let dirs: Vec<String> = targets
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|t| t.as_str())
                        .map(|t| walk::join(base.as_deref().unwrap_or(""), t.trim_end_matches('*')))
                        .collect();
                    if !prefix.is_empty() && !dirs.is_empty() {
                        aliases.push((prefix, dirs));
                    }
                }
            }
            if base.is_some() {
                base_url = base;
            }
        }
        // Framework aliases (Nuxt, Vue CLI and Vite templates use these).
        for (prefix, dir) in
            [("~/", src_dir.clone()), ("@/", src_dir.clone()), ("~~/", String::new()), ("@@/", String::new())]
        {
            if !aliases.iter().any(|(p, _)| p == prefix) {
                aliases.push((prefix.to_string(), vec![dir]));
            }
        }
        aliases.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        Project { pkg, deps, aliases, base_url, nuxt, next, src_dir }
    }

    /// An aliased directory (`~/locales` -> `locales` or `app/locales`).
    pub fn alias_dir(&self, spec: &str) -> Option<String> {
        self.aliases.iter().find_map(|(p, dirs)| spec.strip_prefix(p.as_str()).map(|rest| walk::join(&dirs[0], rest)))
    }

    /// A module specifier, from file `from`, to a project file. `None`: a package or missing file.
    pub fn resolve(&self, idx: &Index, from: &str, spec: &str) -> Option<usize> {
        let spec = spec.split(['?', '#']).next().unwrap_or(spec);
        let mut bases: Vec<String> = Vec::new();
        if spec.starts_with("./") || spec.starts_with("../") || spec == "." || spec == ".." {
            bases.push(walk::join(&walk::parent_dir(from), spec));
        } else if spec.starts_with('/') {
            bases.push(walk::normalize(spec));
        } else {
            for (prefix, dirs) in &self.aliases {
                if let Some(rest) = spec.strip_prefix(prefix.as_str()) {
                    for d in dirs {
                        bases.push(walk::join(d, rest));
                    }
                }
                if spec == prefix.trim_end_matches('/') {
                    for d in dirs {
                        bases.push(d.clone());
                    }
                }
            }
            if let Some(b) = &self.base_url {
                bases.push(walk::join(b, spec));
            }
        }
        for base in bases {
            if let Some(id) = find_module(idx, &base) {
                return Some(id);
            }
        }
        None
    }
}

/// The npm package a bare import specifier names: `lodash/get` -> `lodash`, `@vue/shared/x` -> `@vue/shared`.
pub fn package_of(spec: &str) -> Option<String> {
    let spec = spec.strip_prefix("node:").map(|_| "").unwrap_or(spec);
    if spec.is_empty()
        || spec.starts_with(['.', '/', '~', '#', '$'])
        || spec.starts_with("@/")
        || spec.starts_with("@@/")
        || spec.starts_with("virtual:")
        || spec.contains(':')
    {
        return None;
    }
    let mut parts = spec.split('/');
    let first = parts.next()?;
    if first.starts_with('@') {
        let second = parts.next()?;
        Some(format!("{first}/{second}"))
    } else {
        Some(first.to_string())
    }
}

fn find_module(idx: &Index, base: &str) -> Option<usize> {
    let mut tries = vec![base.to_string()];
    for e in EXTENSIONS {
        tries.push(format!("{base}{e}"));
    }
    // `./x.js` in TypeScript ESM means `./x.ts`.
    for (js, ts) in [(".js", ".ts"), (".js", ".tsx"), (".mjs", ".mts"), (".cjs", ".cts"), (".jsx", ".tsx")] {
        if let Some(stem) = base.strip_suffix(js) {
            tries.push(format!("{stem}{ts}"));
        }
    }
    for e in EXTENSIONS {
        tries.push(format!("{base}/index{e}"));
    }
    tries.into_iter().find_map(|t| idx.by_path.get(&t).copied())
}

// ---------------------------------------------------------------- indexing

struct Ctx<'a> {
    idx: &'a mut Index,
    project: &'a Project,
    file: usize,
    path: String,
    src: &'a str,
    line_offset: usize,
    byte_offset: usize,
    all_paths: &'a [String],
    /// `export { a, b as c }` without a source, applied after the file is read.
    local_exports: Vec<(String, String)>,
    cjs: bool,
    is_config: bool,
}

impl Ctx<'_> {
    fn use_(&mut self, owner: Option<usize>, kind: UseKind) {
        self.idx.files[self.file].uses.push(Use { owner, kind });
    }

    fn import(&mut self, owner: Option<usize>, spec: &str, what: ImportWhat) {
        let target = self.project.resolve(self.idx, &self.path, spec);
        if target.is_none()
            && let Some(p) = package_of(spec)
        {
            self.use_(owner, UseKind::Package(p));
        }
        self.use_(owner, UseKind::Import(target, what));
    }

    fn decl(
        &mut self,
        node: Node,
        name: &str,
        kind: DeclKind,
        parent: Option<usize>,
        exported: bool,
        default: bool,
    ) -> usize {
        let qual = match parent {
            Some(p) => format!("{}.{}", self.idx.decls[p].name, name),
            None => name.to_string(),
        };
        // What removing this declaration deletes: the whole statement, `export` included.
        let mut span = node;
        let mut shared = false;
        if node.kind() == "variable_declarator"
            && let Some(stmt) = node.parent()
        {
            let declarators = named_children(stmt).into_iter().filter(|c| c.kind() == "variable_declarator").count();
            let mut names = Vec::new();
            if let Some(n) = field(node, "name") {
                pattern_names(n, self.src, &mut names);
            }
            shared = declarators > 1 || names.len() > 1;
            span = stmt;
        }
        let mut export_kw = None;
        if let Some(p) = span.parent()
            && p.kind() == "export_statement"
            && parent.is_none()
        {
            if let Some(decl_node) = field(p, "declaration") {
                export_kw = Some((p.start_byte() + self.byte_offset, decl_node.start_byte() + self.byte_offset));
            }
            span = p;
        }
        if kind == DeclKind::ReExport {
            shared = true;
        }
        let start = span.start_byte() + self.byte_offset;
        let end = span.end_byte() + self.byte_offset;
        self.idx.add_decl(Decl {
            file: self.file,
            name: name.to_string(),
            qual,
            kind,
            line: line(node) + self.line_offset,
            end_line: walk::end_line(span) + self.line_offset,
            start_byte: start,
            end_byte: end,
            parent,
            exported,
            default_export: default,
            keep: None,
            bases: Vec::new(),
            fqn: None,
            members: Vec::new(),
            shared,
            export_kw,
            body_len: 0,
        })
    }
}

fn parser_for(path: &str, lang_attr: Option<&str>) -> Parser {
    let mut p = Parser::new();
    let lang: tree_sitter::Language = match lang_attr {
        Some("ts") => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Some("tsx") => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Some(_) => tree_sitter_javascript::LANGUAGE.into(),
        None if path.ends_with(".tsx") => tree_sitter_typescript::LANGUAGE_TSX.into(),
        None if path.ends_with(".ts") || path.ends_with(".mts") || path.ends_with(".cts") => {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
        }
        None => tree_sitter_javascript::LANGUAGE.into(),
    };
    p.set_language(&lang).expect("grammar loads");
    p
}

pub fn index(idx: &mut Index, root: &Path, files: &Files, project: &Project) {
    let ts_files: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let ids: Vec<usize> = ts_files.iter().map(|p| idx.add_file(p.clone(), Lang::Ts)).collect();
    for (path, &id) in ts_files.iter().zip(&ids) {
        let Some(src) = walk::read(root, path) else { continue };
        idx.files[id].lines = src.lines().count();
        if path.ends_with(".vue") || path.ends_with(".svelte") {
            index_sfc(idx, project, id, path, &src, &files.paths);
        } else {
            index_script(idx, project, id, path, &src, None, 0, 0, &files.paths);
        }
    }
    entries(idx, root, files, project);
}

#[allow(clippy::too_many_arguments)]
fn index_script(
    idx: &mut Index,
    project: &Project,
    file: usize,
    path: &str,
    src: &str,
    lang_attr: Option<&str>,
    line_offset: usize,
    byte_offset: usize,
    all_paths: &[String],
) {
    let Some(tree) = parser_for(path, lang_attr).parse(src, None) else { return };
    let root = tree.root_node();
    if root.has_error() {
        idx.files[file].parse_errors = true;
    }
    let mut cx = Ctx {
        idx,
        project,
        file,
        path: path.to_string(),
        src,
        line_offset,
        byte_offset,
        all_paths,
        local_exports: Vec::new(),
        cjs: false,
        is_config: config_re().is_match(path),
    };
    for stmt in named_children(root) {
        statement(&mut cx, stmt);
    }
    let local_exports = std::mem::take(&mut cx.local_exports);
    for (name, alias) in local_exports {
        let local = cx.idx.files[file].top.get(&name).cloned().unwrap_or_default();
        if alias == name && !local.is_empty() {
            for d in local {
                cx.idx.decls[d].exported = true;
            }
        } else {
            let d = cx.decl(root, &alias, DeclKind::ReExport, None, true, alias == "default");
            cx.use_(Some(d), UseKind::Name(name));
        }
    }
}

fn statement(cx: &mut Ctx, node: Node) {
    match node.kind() {
        "import_statement" => import_statement(cx, node),
        "export_statement" => export_statement(cx, node),
        "expression_statement"
            if text(node, cx.src).contains("module.exports") || text(node, cx.src).starts_with("exports.") =>
        {
            cx.cjs = true;
            collect(cx, node, None);
        }
        _ => {
            if !declaration(cx, node, false, false) {
                collect(cx, node, None);
            }
        }
    }
}

fn import_statement(cx: &mut Ctx, node: Node) {
    let Some(source) = field(node, "source") else { return };
    let spec = string_value(source, cx.src);
    let mut any = false;
    for child in named_children(node) {
        if child.kind() != "import_clause" {
            continue;
        }
        for part in named_children(child) {
            any = true;
            match part.kind() {
                "identifier" => cx.import(None, &spec, ImportWhat::Default),
                "namespace_import" => cx.import(None, &spec, ImportWhat::All),
                "named_imports" => {
                    let names: Vec<String> = named_children(part)
                        .into_iter()
                        .filter(|s| s.kind() == "import_specifier")
                        .filter_map(|s| field(s, "name").map(|n| text(n, cx.src).to_string()))
                        .collect();
                    cx.import(None, &spec, ImportWhat::Named(names));
                }
                _ => {}
            }
        }
    }
    if !any {
        cx.import(None, &spec, ImportWhat::SideEffect);
    }
}

fn export_statement(cx: &mut Ctx, node: Node) {
    let is_default = (0..node.child_count()).any(|i| node.child(i).is_some_and(|c| c.kind() == "default"));
    if let Some(source) = field(node, "source") {
        let spec = string_value(source, cx.src);
        let target = cx.project.resolve(cx.idx, &cx.path, &spec);
        if target.is_none()
            && let Some(p) = package_of(&spec)
        {
            cx.use_(None, UseKind::Package(p));
        }
        let clause = named_children(node).into_iter().find(|c| c.kind() == "export_clause");
        let ns = named_children(node).into_iter().find(|c| c.kind() == "namespace_export");
        if let Some(clause) = clause {
            for spec_node in named_children(clause) {
                let Some(name) = field(spec_node, "name") else { continue };
                let name = text(name, cx.src).to_string();
                let alias = field(spec_node, "alias").map(|a| text(a, cx.src).to_string()).unwrap_or(name.clone());
                let d = cx.decl(spec_node, &alias, DeclKind::ReExport, None, true, alias == "default");
                let what = if name == "default" { ImportWhat::Default } else { ImportWhat::Named(vec![name]) };
                cx.use_(Some(d), UseKind::Import(target, what));
            }
        } else if let Some(ns) = ns {
            let alias = named_children(ns).last().map(|a| text(*a, cx.src).to_string()).unwrap_or_default();
            let d = cx.decl(ns, &alias, DeclKind::ReExport, None, true, false);
            cx.use_(Some(d), UseKind::Import(target, ImportWhat::All));
        } else if let Some(t) = target {
            cx.idx.files[cx.file].star_exports.push(t);
        }
        return;
    }
    if let Some(decl) = field(node, "declaration")
        && declaration(cx, decl, true, is_default)
    {
        return;
    }
    if let Some(clause) = named_children(node).into_iter().find(|c| c.kind() == "export_clause") {
        for spec_node in named_children(clause) {
            let Some(name) = field(spec_node, "name") else { continue };
            let name = text(name, cx.src).to_string();
            let alias = field(spec_node, "alias").map(|a| text(a, cx.src).to_string()).unwrap_or(name.clone());
            cx.local_exports.push((name, alias));
        }
        return;
    }
    if is_default {
        // `export default <expression>`: an anonymous default export that owns what it uses.
        let value = field(node, "value").or_else(|| named_children(node).into_iter().last());
        let d = cx.decl(node, "default", DeclKind::ReExport, None, true, true);
        if let Some(v) = value {
            if matches!(v.kind(), "function_expression" | "class" | "arrow_function" | "function") {
                cx.idx.decls[d].kind = DeclKind::Function;
            }
            collect(cx, v, Some(d));
        }
    }
}

/// Index a top-level declaration. Returns false if `node` isn't one.
fn declaration(cx: &mut Ctx, node: Node, exported: bool, default: bool) -> bool {
    let kind = node.kind();
    match kind {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            let name = field(node, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_else(|| "default".into());
            let d = cx.decl(node, &name, DeclKind::Function, None, exported, default);
            collect_children(cx, node, Some(d), &["name"]);
            true
        }
        "class_declaration" | "abstract_class_declaration" | "class" => {
            class(cx, node, exported, default);
            true
        }
        "lexical_declaration" | "variable_declaration" => {
            for declarator in named_children(node).into_iter().filter(|c| c.kind() == "variable_declarator") {
                let Some(name_node) = field(declarator, "name") else { continue };
                let mut names = Vec::new();
                pattern_names(name_node, cx.src, &mut names);
                let mut first = None;
                for n in names {
                    let d = cx.decl(declarator, &n, DeclKind::Variable, None, exported, default);
                    first.get_or_insert(d);
                }
                if let Some(v) = field(declarator, "value") {
                    collect(cx, v, first);
                }
                if let Some(t) = field(declarator, "type") {
                    collect(cx, t, first);
                }
            }
            true
        }
        "interface_declaration" | "type_alias_declaration" => {
            let Some(name) = field(node, "name") else { return false };
            let k = if kind == "interface_declaration" { DeclKind::Interface } else { DeclKind::Type };
            let d = cx.decl(node, text(name, cx.src), k, None, exported, default);
            collect_children(cx, node, Some(d), &["name"]);
            true
        }
        "enum_declaration" => {
            let Some(name) = field(node, "name") else { return false };
            let d = cx.decl(node, text(name, cx.src), DeclKind::Enum, None, exported, default);
            collect_children(cx, node, Some(d), &["name"]);
            true
        }
        "ambient_declaration" => {
            // `declare ...`: describes something defined elsewhere; keep its uses alive.
            collect(cx, node, None);
            true
        }
        "internal_module" | "module" => {
            let name = field(node, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_default();
            let d = cx.decl(node, &name, DeclKind::Variable, None, exported, default);
            collect_children(cx, node, Some(d), &["name"]);
            true
        }
        _ => false,
    }
}

fn class(cx: &mut Ctx, node: Node, exported: bool, default: bool) {
    let name = field(node, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_else(|| "default".into());
    let d = cx.decl(node, &name, DeclKind::Class, None, exported, default);
    for child in named_children(node) {
        match child.kind() {
            "class_heritage" => {
                for clause in named_children(child) {
                    for b in named_children(clause) {
                        let base = base_of(cx, b);
                        cx.idx.decls[d].bases.push(base);
                    }
                }
                collect(cx, child, Some(d));
            }
            "class_body" => {
                for m in named_children(child) {
                    member(cx, m, d);
                }
            }
            "decorator" => collect(cx, child, Some(d)),
            _ => {}
        }
    }
}

fn base_of(cx: &Ctx, node: Node) -> Base {
    let name = match node.kind() {
        "identifier" | "type_identifier" => text(node, cx.src).to_string(),
        "generic_type" | "call_expression" => match named_children(node).first() {
            Some(n) => return base_of(cx, *n),
            None => return Base::External,
        },
        _ => return Base::External, // `extends ns.Thing`, mixins: can't tell
    };
    if cx.idx.files[cx.file].top.contains_key(&name) {
        return Base::Local(name);
    }
    // Imported from a project file?
    for u in &cx.idx.files[cx.file].uses {
        if u.owner.is_none()
            && let UseKind::Import(Some(t), ImportWhat::Named(names)) = &u.kind
            && names.contains(&name)
        {
            return Base::Imported(*t, name);
        }
    }
    Base::External
}

fn member(cx: &mut Ctx, node: Node, class: usize) {
    let kind = match node.kind() {
        "method_definition" | "method_signature" | "abstract_method_signature" => DeclKind::Method,
        "public_field_definition" | "field_definition" | "property_signature" => DeclKind::Property,
        "decorator" => {
            collect(cx, node, Some(class));
            return;
        }
        _ => {
            collect(cx, node, Some(class));
            return;
        }
    };
    let name_node = field(node, "name").or_else(|| field(node, "property"));
    let Some(name_node) = name_node else {
        collect(cx, node, Some(class));
        return;
    };
    let name = text(name_node, cx.src).trim_start_matches('#').to_string();
    let m = cx.decl(node, &name, kind, Some(class), false, false);
    if name == "constructor" {
        cx.idx.decls[m].keep = Some("constructor: runs on `new`".into());
    } else if text(node, cx.src).trim_start().starts_with('@') {
        cx.idx.decls[m].keep = Some("decorated: wired by a framework".into());
    } else if name.starts_with('[') {
        cx.idx.decls[m].keep = Some("computed name (`[Symbol.iterator]`): used implicitly".into());
    }
    collect_children(cx, node, Some(m), &["name"]);
}

fn pattern_names(node: Node, src: &str, out: &mut Vec<String>) {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => out.push(text(node, src).to_string()),
        _ => {
            for c in named_children(node) {
                if c.kind() == "pair_pattern" {
                    if let Some(v) = field(c, "value") {
                        pattern_names(v, src, out);
                    }
                } else {
                    pattern_names(c, src, out);
                }
            }
        }
    }
}

fn collect_children(cx: &mut Ctx, node: Node, owner: Option<usize>, skip_fields: &[&str]) {
    let mut cursor = node.walk();
    for (i, child) in node.children(&mut cursor).enumerate() {
        let f = node.field_name_for_child(i as u32);
        if f.is_some_and(|f| skip_fields.contains(&f)) {
            continue;
        }
        collect(cx, child, owner);
    }
}

const PATH_PREFIXES: &[&str] = &["./", "../", "~/", "@/", "~~/", "@@/"];

/// Every use inside `node`, owned by `owner`.
fn collect(cx: &mut Ctx, node: Node, owner: Option<usize>) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "identifier" | "type_identifier" | "shorthand_property_identifier" | "jsx_identifier" => {
                cx.use_(owner, UseKind::Name(text(n, cx.src).to_string()));
            }
            "property_identifier" | "private_property_identifier" => {
                let parent = n.parent().map(|p| p.kind());
                if matches!(parent, Some("member_expression") | Some("optional_chain") | Some("subscript_expression")) {
                    cx.use_(owner, UseKind::Member(text(n, cx.src).trim_start_matches('#').to_string()));
                }
            }
            "call_expression" => {
                call(cx, n, owner);
                for c in named_children(n) {
                    stack.push(c);
                }
                continue;
            }
            "string" | "template_string" => {
                let v = string_value(n, cx.src);
                if PATH_PREFIXES.iter().any(|p| v.starts_with(p)) && !v.contains("${") {
                    if let Some(t) = cx.project.resolve(cx.idx, &cx.path, &v) {
                        cx.use_(owner, UseKind::File(t));
                    } else if cx.is_config {
                        path_string(cx, owner, &v);
                    }
                } else if looks_like_path(&v) {
                    path_string(cx, owner, &v);
                } else if is_identifier(&v) {
                    // `obj[key]`, `emit('name')`, decorators and DI tokens name members by string.
                    cx.use_(owner, UseKind::Member(v.clone()));
                }
                if n.kind() == "template_string" {
                    for c in named_children(n) {
                        stack.push(c);
                    }
                }
                continue;
            }
            _ => {}
        }
        let mut cursor = n.walk();
        for c in n.named_children(&mut cursor) {
            stack.push(c);
        }
    }
}

fn looks_like_path(s: &str) -> bool {
    s.contains('/') && s.len() < 300 && !s.contains("://") && !s.contains("${") && !s.contains(char::is_whitespace)
}

/// A path written in a string (`mix.js('resources/js/app.js')`, `langDir: '~/locales/'`,
/// `'<rootDir>/fileMock.js'`): the file, or in config files every file in the directory.
fn path_string(cx: &mut Ctx, owner: Option<usize>, raw: &str) {
    let v = raw.trim_start_matches("<rootDir>/");
    let candidates = [
        cx.project.resolve(cx.idx, &cx.path, v),
        cx.project.resolve(cx.idx, "", &format!("./{}", v.trim_start_matches("./"))),
        cx.project.resolve(cx.idx, &format!("{}/x", cx.project.src_dir), &format!("./{}", v.trim_start_matches("./"))),
    ];
    if let Some(t) = candidates.into_iter().flatten().next() {
        cx.use_(owner, UseKind::File(t));
        return;
    }
    if !cx.is_config {
        return;
    }
    let dir = v.trim_end_matches('/');
    let dirs = [cx.project.alias_dir(dir), Some(walk::normalize(dir)), Some(walk::join(&cx.project.src_dir, dir))];
    for d in dirs.into_iter().flatten() {
        if d.is_empty() {
            continue;
        }
        let prefix = format!("{d}/");
        let hits: Vec<usize> = cx
            .all_paths
            .iter()
            .filter(|p| p.starts_with(&prefix))
            .filter_map(|p| cx.idx.by_path.get(p).copied())
            .collect();
        if !hits.is_empty() {
            for h in hits {
                cx.use_(owner, UseKind::Import(Some(h), ImportWhat::All));
            }
            return;
        }
    }
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 80
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn call(cx: &mut Ctx, n: Node, owner: Option<usize>) {
    let Some(func) = field(n, "function") else { return };
    let ftext = text(func, cx.src);
    let args: Vec<Node> = field(n, "arguments")
        .map(named_children)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.kind() != "comment")
        .collect();
    let first = args.first().copied();
    match ftext {
        "import" | "require" => {
            if let Some(a) = first {
                if a.kind() == "string" {
                    let spec = string_value(a, cx.src);
                    cx.import(owner, &spec, ImportWhat::All);
                } else if a.kind() == "template_string" {
                    // import(`./locales/${lang}.js`): everything that could match.
                    let raw = string_value(a, cx.src);
                    let prefix = raw.split("${").next().unwrap_or("");
                    let suffix = raw.rsplit('}').next().unwrap_or("");
                    let dir_spec = &prefix[..prefix.rfind('/').map(|i| i + 1).unwrap_or(0)];
                    files_matching(cx, owner, dir_spec, |p| {
                        p.ends_with(suffix) && p.contains(&prefix[dir_spec.len()..])
                    });
                }
            }
        }
        "require.context" => {
            if let Some(a) = first.filter(|a| a.kind() == "string") {
                let dir = string_value(a, cx.src);
                let filter = args.get(2).map(|r| text(*r, cx.src).trim_matches('/').to_string());
                let re = filter.and_then(|f| Regex::new(f.rsplit_once('/').map(|(p, _)| p).unwrap_or(&f)).ok());
                files_matching(cx, owner, &format!("{}/", dir.trim_end_matches('/')), |p| {
                    re.as_ref().is_none_or(|r| r.is_match(p))
                });
            }
        }
        f if f.ends_with("import.meta.glob") || f.ends_with("import.meta.globEager") => {
            let mut patterns = Vec::new();
            for a in args.iter().take(1) {
                match a.kind() {
                    "string" => patterns.push(string_value(*a, cx.src)),
                    "array" => patterns.extend(
                        named_children(*a)
                            .into_iter()
                            .filter(|e| e.kind() == "string")
                            .map(|e| string_value(e, cx.src)),
                    ),
                    _ => {}
                }
            }
            for pattern in patterns {
                let negate = pattern.starts_with('!');
                if negate {
                    continue;
                }
                let base = walk::join(&walk::parent_dir(&cx.path), &pattern);
                let re = Regex::new(&walk::glob_to_regex(&base)).ok();
                let hits: Vec<usize> = cx
                    .all_paths
                    .iter()
                    .filter(|p| re.as_ref().is_some_and(|r| r.is_match(p)))
                    .filter_map(|p| cx.idx.by_path.get(p).copied())
                    .collect();
                for h in hits {
                    cx.use_(owner, UseKind::Import(Some(h), ImportWhat::All));
                }
            }
        }
        _ => {}
    }
}

/// Every project file under `dir_spec` (relative to the current file, or an alias) that `keep` accepts.
fn files_matching(cx: &mut Ctx, owner: Option<usize>, dir_spec: &str, keep: impl Fn(&str) -> bool) {
    let dir = if dir_spec.starts_with('.') {
        walk::join(&walk::parent_dir(&cx.path), dir_spec)
    } else {
        cx.project
            .aliases
            .iter()
            .find_map(|(p, dirs)| dir_spec.strip_prefix(p.as_str()).map(|rest| walk::join(&dirs[0], rest)))
            .unwrap_or_else(|| walk::normalize(dir_spec))
    };
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let hits: Vec<usize> = cx
        .all_paths
        .iter()
        .filter(|p| p.starts_with(&prefix) && keep(&p[prefix.len()..]))
        .filter_map(|p| cx.idx.by_path.get(p).copied())
        .collect();
    for h in hits {
        cx.use_(owner, UseKind::Import(Some(h), ImportWhat::All));
    }
}

/// Vue and Svelte: script blocks are code; the template uses names.
fn index_sfc(idx: &mut Index, project: &Project, file: usize, path: &str, src: &str, all_paths: &[String]) {
    let script = crate::re!(r#"(?s)<script\b([^>]*)>(.*?)</script>"#);
    let lang_re = crate::re!(r#"\blang\s*=\s*["']([a-z]+)["']"#);
    let mut template = src.to_string();
    for cap in script.captures_iter(src) {
        let body = cap.get(2).unwrap();
        let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let lang = lang_re.captures(attrs).map(|c| c[1].to_string());
        let lang = match lang.as_deref() {
            Some("ts") => Some("ts"),
            Some("tsx") => Some("tsx"),
            _ => Some("js"),
        };
        let line_offset = src[..body.start()].matches('\n').count();
        index_script(idx, project, file, path, body.as_str(), lang, line_offset, body.start(), all_paths);
        template.replace_range(body.range(), &" ".repeat(body.len()));
    }
    let style = crate::re!(r"(?s)<style\b[^>]*>.*?</style>");
    let template = style.replace_all(&template, "");
    let ident = crate::re!(r"[A-Za-z_$][\w$]*");
    let kebab = crate::re!(r"</?([a-z][a-z0-9]*(?:-[a-z0-9]+)+)");
    let mut seen = HashSet::new();
    for m in ident.find_iter(&template) {
        if seen.insert(m.as_str().to_string()) {
            idx.files[file].uses.push(Use { owner: None, kind: UseKind::Name(m.as_str().to_string()) });
            idx.files[file].uses.push(Use { owner: None, kind: UseKind::Member(m.as_str().to_string()) });
        }
    }
    for c in kebab.captures_iter(&template) {
        let pascal: String = c[1]
            .split('-')
            .map(|w| {
                let mut ch = w.chars();
                ch.next().map(|f| f.to_ascii_uppercase().to_string() + ch.as_str()).unwrap_or_default()
            })
            .collect();
        if seen.insert(pascal.clone()) {
            idx.files[file].uses.push(Use { owner: None, kind: UseKind::Name(pascal) });
        }
    }
}

// ---------------------------------------------------------------- entry points

fn config_re() -> &'static Regex {
    crate::re!(
        r"(^|/)(\.[\w.-]*rc\.[cm]?[jt]s|[\w.-]+\.config\.[cm]?[jt]s|jest\.\w+\.[cm]?js|webpack\.mix\.js|[Gg]ulpfile\.[cm]?[jt]s|Gruntfile\.[cm]?js|\.storybook/.*)$"
    )
}

fn entries(idx: &mut Index, root: &Path, files: &Files, project: &Project) {
    let add = |idx: &mut Index, path: &str, mode: EntryMode, why: &str| {
        if let Some(&id) = idx.by_path.get(path) {
            idx.entry(id, mode, why);
        }
    };
    let ts_paths: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let test_re =
        crate::re!(r"(^|/)(__tests__|__mocks__|tests?|e2e|cypress|spec)/|\.(spec|test|e2e|cy|stories)\.[cm]?[jt]sx?$");
    let config_re = config_re();
    for p in &ts_paths {
        if p.ends_with(".d.ts") {
            add(idx, p, EntryMode::All, "type declarations are global");
        } else if test_re.is_match(p) {
            add(idx, p, EntryMode::Load, "test or story file: the runner loads it");
        } else if config_re.is_match(p) {
            // Tools import the config's exports (usually `export default`).
            add(idx, p, EntryMode::Public, "tool config: the tool loads it");
        }
    }

    // package.json: the package's public API, binaries and scripts.
    let pkg = project.pkg.clone();
    let mut publics = Vec::new();
    for key in ["main", "module", "browser", "types", "typings"] {
        if let Some(s) = pkg.get(key).and_then(|v| v.as_str()) {
            publics.push(s.to_string());
        }
    }
    fn strings(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Object(m) => m.values().for_each(|x| strings(x, out)),
            Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            _ => {}
        }
    }
    if let Some(e) = pkg.get("exports") {
        strings(e, &mut publics);
    }
    let mut bins = Vec::new();
    if let Some(b) = pkg.get("bin") {
        strings(b, &mut bins);
    }
    for (list, mode, why) in [
        (publics, EntryMode::Public, "package entry point (package.json)"),
        (bins, EntryMode::Load, "package binary (package.json bin)"),
    ] {
        for s in list {
            if let Some(id) = project.resolve(idx, "package.json", &format!("./{}", s.trim_start_matches("./"))) {
                idx.entry(id, mode, why);
            }
        }
    }
    if let Some(scripts) = pkg.get("scripts").and_then(|v| v.as_object()) {
        let token = crate::re!(r"[\w./@-]+\.[cm]?[jt]sx?\b");
        for cmd in scripts.values().filter_map(|v| v.as_str()) {
            for t in token.find_iter(cmd) {
                if let Some(id) =
                    project.resolve(idx, "package.json", &format!("./{}", t.as_str().trim_start_matches("./")))
                {
                    idx.entry(id, EntryMode::Load, "run by a package.json script");
                }
            }
        }
    }
    // index.html entry scripts (Vite and friends).
    for html in ["index.html", "src/index.html"] {
        if let Some(text) = walk::read(root, html) {
            let src_re = crate::re!(r#"<script[^>]*\bsrc\s*=\s*["']([^"']+)["']"#);
            for c in src_re.captures_iter(&text) {
                let spec = c[1].trim_start_matches('/');
                if let Some(id) = project.resolve(idx, html, &format!("./{spec}")) {
                    idx.entry(id, EntryMode::Load, "loaded by index.html");
                }
            }
        }
    }
    // Conventional entry files.
    let s = if project.src_dir.is_empty() { String::new() } else { format!("{}/", project.src_dir) };
    for stem in ["main", "index", "app", "server", "cli"] {
        for base in [format!("{s}{stem}"), stem.to_string(), format!("src/{stem}")] {
            if let Some(id) = find_module(idx, &base) {
                idx.entry(id, EntryMode::Load, "conventional entry file");
            }
        }
    }

    // Frameworks: files they load by convention.
    let mut conv: Vec<(String, &str)> = Vec::new();
    if project.nuxt {
        let s = &s;
        for d in ["pages", "layouts", "middleware", "plugins", "components", "composables", "utils", "modules", "store"]
        {
            conv.push((format!("{s}{d}/"), "Nuxt loads or auto-imports this directory"));
            conv.push((format!("{d}/"), "Nuxt loads or auto-imports this directory"));
        }
        for f in
            ["app.vue", "error.vue", "app.config.ts", "app.config.js", "router.options.ts", "app/router.options.ts"]
        {
            conv.push((format!("{s}{f}"), "Nuxt app file"));
            conv.push((f.to_string(), "Nuxt app file"));
        }
        conv.push(("server/".into(), "Nuxt server routes"));
        if project.deps.contains("@nuxtjs/router") {
            conv.push((format!("{s}router.js"), "@nuxtjs/router loads router.js"));
            conv.push((format!("{s}router.ts"), "@nuxtjs/router loads router.ts"));
        }
        if project.deps.contains("@nuxtjs/i18n") {
            conv.push(("i18n/".into(), "@nuxtjs/i18n locale files"));
            conv.push((format!("{s}locales/"), "@nuxtjs/i18n locale files"));
        }
    }
    if project.next {
        for base in ["", "src/"] {
            conv.push((format!("{base}pages/"), "Next.js route"));
            conv.push((format!("{base}app/"), "Next.js app route"));
            conv.push((format!("{base}middleware."), "Next.js middleware"));
            conv.push((format!("{base}instrumentation."), "Next.js instrumentation"));
        }
    }
    for p in &ts_paths {
        for (prefix, why) in &conv {
            if p.starts_with(prefix.as_str()) || p == prefix {
                add(idx, p, EntryMode::All, why);
                break;
            }
        }
    }
}
