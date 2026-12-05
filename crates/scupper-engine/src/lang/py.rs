//! Python.

use std::collections::HashSet;
use std::path::Path;

use regex::Regex;
use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::walk::{self, Files, field, line, named_children, string_value, text};

pub fn is_source(path: &str) -> bool {
    path.ends_with(".py") || path.ends_with(".pyi")
}

/// Decorators that don't register a function with a framework: the function is
/// still only alive if something calls it.
const PLAIN_DECORATORS: &[&str] = &[
    "staticmethod",
    "classmethod",
    "property",
    "cached_property",
    "functools.cached_property",
    "functools.wraps",
    "wraps",
    "abstractmethod",
    "abc.abstractmethod",
    "dataclass",
    "dataclasses.dataclass",
    "override",
    "typing.override",
    "overload",
    "typing.overload",
    "final",
    "typing.final",
    "functools.lru_cache",
    "lru_cache",
    "functools.cache",
    "cache",
    "contextmanager",
    "contextlib.contextmanager",
    "asynccontextmanager",
    "contextlib.asynccontextmanager",
    "total_ordering",
    "functools.total_ordering",
    "unique",
    "enum.unique",
    "deprecated",
];

pub struct Project {
    pub text: String,
    pub django: bool,
    /// Directories module names are relative to: the repo root, and `src/` if present.
    pub roots: Vec<String>,
}

impl Project {
    pub fn load(root: &Path) -> Self {
        let mut text = String::new();
        for f in ["pyproject.toml", "setup.cfg", "setup.py", "requirements.txt", "requirements/base.txt", "Pipfile"] {
            if let Some(t) = walk::read(root, f) {
                text.push_str(&t);
                text.push('\n');
            }
        }
        let django = crate::re!(r#"(?i)["'\s=]django\b"#).is_match(&text) || walk::exists(root, "manage.py");
        let mut roots = vec![String::new()];
        if walk::exists(root, "src") {
            roots.push("src".to_string());
        }
        Project { text, django, roots }
    }

    fn module_name(&self, path: &str) -> Vec<String> {
        let stem = path.trim_end_matches(".pyi").trim_end_matches(".py");
        let stem = stem.strip_suffix("/__init__").unwrap_or(stem);
        let mut names = Vec::new();
        for r in &self.roots {
            let rel = if r.is_empty() { Some(stem) } else { stem.strip_prefix(&format!("{r}/")) };
            if let Some(rel) = rel
                && !rel.is_empty()
                && rel != "__init__"
            {
                names.push(rel.replace('/', "."));
            }
        }
        names
    }
}

struct Ctx<'a> {
    idx: &'a mut Index,
    file: usize,
    src: &'a str,
    /// Package of this module, for relative imports (`a.b` for `a/b/c.py`).
    package: Vec<String>,
    /// Local names bound by `from x import y` -> (file, name), for resolving base classes.
    imported: Vec<(String, usize, String)>,
}

impl Ctx<'_> {
    fn use_(&mut self, owner: Option<usize>, kind: UseKind) {
        self.idx.files[self.file].uses.push(Use { owner, kind });
    }

    fn decl(&mut self, node: Node, name: &str, kind: DeclKind, parent: Option<usize>) -> usize {
        let qual = match parent {
            Some(p) => format!("{}.{}", self.idx.decls[p].name, name),
            None => name.to_string(),
        };
        let keep = (parent.is_some() && name.starts_with("__") && name.ends_with("__"))
            .then(|| "special method: Python calls it implicitly".to_string());
        self.idx.add_decl(Decl {
            file: self.file,
            name: name.to_string(),
            qual,
            kind,
            line: line(node),
            end_line: walk::end_line(node),
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
            parent,
            exported: true,
            default_export: false,
            keep,
            bases: Vec::new(),
            fqn: None,
            members: Vec::new(),
            shared: false,
            export_kw: None,
            body_len: 0,
        })
    }

    /// `a.b.c` -> the file of the longest existing module prefix.
    fn module(&self, dotted: &str) -> Option<usize> {
        let parts: Vec<&str> = dotted.split('.').collect();
        (1..=parts.len()).rev().find_map(|cut| self.idx.py_modules.get(&parts[..cut].join(".")).copied())
    }

    fn import_module(&mut self, owner: Option<usize>, dotted: &str) {
        // `import a.b.c` runs a, a.b and a.b.c.
        let parts: Vec<&str> = dotted.split('.').collect();
        if !self.idx.py_modules.contains_key(parts[0]) {
            self.use_(owner, UseKind::Package(parts[0].to_string()));
        }
        for cut in 1..=parts.len() {
            if let Some(&f) = self.idx.py_modules.get(&parts[..cut].join(".")) {
                self.use_(owner, UseKind::Import(Some(f), ImportWhat::Module));
            }
        }
    }
}

pub fn index(idx: &mut Index, root: &Path, files: &Files, project: &Project) {
    let py: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let ids: Vec<usize> = py.iter().map(|p| idx.add_file(p.clone(), Lang::Py)).collect();
    for (path, &id) in py.iter().zip(&ids) {
        for name in project.module_name(path) {
            // A .py file wins over a .pyi stub of the same module.
            if path.ends_with(".py") || !idx.py_modules.contains_key(&name) {
                idx.py_modules.insert(name, id);
            }
        }
    }
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into()).expect("grammar loads");
    let mut mains = Vec::new();
    for (path, &id) in py.iter().zip(&ids) {
        let Some(src) = walk::read(root, path) else { continue };
        idx.files[id].lines = src.lines().count();
        let Some(tree) = parser.parse(&src, None) else { continue };
        if tree.root_node().has_error() {
            idx.files[id].parse_errors = true;
        }
        let module = project.module_name(path).into_iter().next().unwrap_or_default();
        let mut package: Vec<String> = module.split('.').filter(|s| !s.is_empty()).map(str::to_string).collect();
        if !path.ends_with("__init__.py") {
            package.pop();
        }
        let mut cx = Ctx { idx, file: id, src: &src, package, imported: Vec::new() };
        for stmt in named_children(tree.root_node()) {
            statement(&mut cx, stmt);
        }
        if src.contains("__name__") && crate::re!(r#"if\s+__name__\s*==\s*["']__main__["']"#).is_match(&src) {
            mains.push(id);
        }
        // A package's __init__ is loaded with any of its modules.
        {
            let init = walk::join(&walk::parent_dir(path), "__init__.py");
            if init != *path
                && let Some(&i) = idx.by_path.get(&init)
            {
                idx.files[id].uses.push(Use { owner: None, kind: UseKind::File(i) });
            }
        }
    }
    for id in mains {
        idx.entry(id, EntryMode::Load, "runs as a script (if __name__ == \"__main__\")");
    }
    entries(idx, files, project);
}

fn statement(cx: &mut Ctx, node: Node) {
    match node.kind() {
        "import_statement" => import(cx, node, None),
        "import_from_statement" => import_from(cx, node, None),
        "function_definition" | "class_definition" => {
            definition(cx, node, None, None);
        }
        "decorated_definition" => {
            if let Some(def) = field(node, "definition") {
                let d = definition(cx, def, None, Some(node));
                decorators(cx, node, d);
            }
        }
        "expression_statement" => {
            // `__all__ = [...]`: the module's declared public names.
            let t = text(node, cx.src);
            if t.trim_start().starts_with("__all__") {
                let s = crate::re!(r#"["'](\w+)["']"#);
                let names: Vec<String> = s.captures_iter(t).map(|c| c[1].to_string()).collect();
                for n in names {
                    cx.use_(None, UseKind::Name(n));
                }
            }
            collect(cx, node, None);
        }
        _ => collect(cx, node, None),
    }
}

fn import(cx: &mut Ctx, node: Node, owner: Option<usize>) {
    for c in named_children(node) {
        let dotted = match c.kind() {
            "dotted_name" => text(c, cx.src).to_string(),
            "aliased_import" => field(c, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_default(),
            _ => continue,
        };
        cx.import_module(owner, &dotted);
    }
}

fn import_from(cx: &mut Ctx, node: Node, owner: Option<usize>) {
    let Some(module_node) = field(node, "module_name") else { return };
    let raw = text(module_node, cx.src);
    let dotted = if raw.starts_with('.') {
        let dots = raw.chars().take_while(|&c| c == '.').count();
        let mut base = cx.package.clone();
        for _ in 1..dots {
            base.pop();
        }
        let rest = &raw[dots..];
        let mut parts = base;
        if !rest.is_empty() {
            parts.extend(rest.split('.').map(str::to_string));
        }
        parts.join(".")
    } else {
        raw.to_string()
    };
    if !dotted.is_empty() {
        cx.import_module(owner, &dotted);
    }
    let target = if dotted.is_empty() { None } else { cx.idx.py_modules.get(&dotted).copied() };
    let mut names = Vec::new();
    for c in named_children(node) {
        if c.id() == module_node.id() {
            continue;
        }
        match c.kind() {
            "wildcard_import" => {
                cx.use_(owner, UseKind::Import(target, ImportWhat::All));
            }
            "dotted_name" | "aliased_import" => {
                let name_node = if c.kind() == "aliased_import" { field(c, "name") } else { Some(c) };
                let Some(name_node) = name_node else { continue };
                let name = text(name_node, cx.src).to_string();
                let local = if c.kind() == "aliased_import" {
                    field(c, "alias").map(|a| text(a, cx.src).to_string()).unwrap_or(name.clone())
                } else {
                    name.clone()
                };
                // `from pkg import submodule`
                let sub = if dotted.is_empty() { name.clone() } else { format!("{dotted}.{name}") };
                if let Some(&f) = cx.idx.py_modules.get(&sub) {
                    cx.use_(owner, UseKind::Import(Some(f), ImportWhat::Module));
                } else {
                    names.push(name.clone());
                    if let Some(t) = target {
                        cx.imported.push((local, t, name));
                    }
                }
            }
            _ => {}
        }
    }
    if !names.is_empty() {
        cx.use_(owner, UseKind::Import(target, ImportWhat::Named(names)));
    }
}

/// A function or class definition. Returns its declaration.
fn definition(cx: &mut Ctx, node: Node, parent: Option<usize>, outer: Option<Node>) -> usize {
    let name = field(node, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_default();
    let span = outer.unwrap_or(node);
    if node.kind() == "class_definition" {
        let d = cx.decl(span, &name, DeclKind::Class, parent);
        if let Some(args) = field(node, "superclasses") {
            for b in named_children(args) {
                if b.kind() == "keyword_argument" {
                    continue; // metaclass=...
                }
                let base = base_of(cx, b);
                cx.idx.decls[d].bases.push(base);
            }
            collect(cx, args, Some(d));
        }
        if let Some(body) = field(node, "body") {
            cx.idx.decls[d].body_len = named_children(body).into_iter().filter(|s| s.kind() != "comment").count();
            for stmt in named_children(body) {
                match stmt.kind() {
                    "function_definition" => {
                        definition(cx, stmt, Some(d), None);
                    }
                    "decorated_definition" => {
                        if let Some(def) = field(stmt, "definition") {
                            let m = definition(cx, def, Some(d), Some(stmt));
                            decorators(cx, stmt, m);
                        }
                    }
                    _ => collect(cx, stmt, Some(d)),
                }
            }
        }
        d
    } else {
        let kind = if parent.is_some() { DeclKind::Method } else { DeclKind::Function };
        let d = cx.decl(span, &name, kind, parent);
        for f in ["parameters", "return_type", "body"] {
            if let Some(n) = field(node, f) {
                collect(cx, n, Some(d));
            }
        }
        d
    }
}

fn decorators(cx: &mut Ctx, node: Node, d: usize) {
    for dec in named_children(node).into_iter().filter(|c| c.kind() == "decorator") {
        let t = text(dec, cx.src).trim_start_matches('@').trim().to_string();
        let head = t.split('(').next().unwrap_or("").trim().to_string();
        // `@x.setter`, `@x.getter`, `@x.deleter` belong to a property.
        let plain = PLAIN_DECORATORS.contains(&head.as_str())
            || head.ends_with(".setter")
            || head.ends_with(".getter")
            || head.ends_with(".deleter");
        if !plain && cx.idx.decls[d].keep.is_none() {
            cx.idx.decls[d].keep = Some(format!("registered by the @{head} decorator"));
        }
        collect(cx, dec, Some(d));
    }
}

fn base_of(cx: &Ctx, node: Node) -> Base {
    match node.kind() {
        "identifier" => {
            let name = text(node, cx.src);
            if cx.idx.files[cx.file].top.contains_key(name) {
                return Base::Local(name.to_string());
            }
            for (local, file, orig) in &cx.imported {
                if local == name {
                    return Base::Imported(*file, orig.clone());
                }
            }
            Base::External
        }
        "attribute" => {
            // `module.Class`: a project module imported as a whole?
            let t = text(node, cx.src);
            if let Some((module, class)) = t.rsplit_once('.')
                && let Some(f) = cx.module(module)
                && cx.idx.files[f].top.contains_key(class)
            {
                return Base::Imported(f, class.to_string());
            }
            Base::External
        }
        _ => Base::External,
    }
}

fn collect(cx: &mut Ctx, node: Node, owner: Option<usize>) {
    let dotted_re = crate::re!(r"^[A-Za-z_]\w*(\.[A-Za-z_]\w*)+(:\w+)?$");
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "identifier" => cx.use_(owner, UseKind::Name(text(n, cx.src).to_string())),
            "attribute" => {
                if let Some(a) = field(n, "attribute") {
                    cx.use_(owner, UseKind::Member(text(a, cx.src).to_string()));
                }
                if let Some(o) = field(n, "object") {
                    stack.push(o);
                }
                continue;
            }
            "keyword_argument" => {
                // `f(name=...)` names a parameter, not a variable.
                if let Some(v) = field(n, "value") {
                    stack.push(v);
                }
                continue;
            }
            "import_statement" => {
                import(cx, n, owner);
                continue;
            }
            "import_from_statement" => {
                import_from(cx, n, owner);
                continue;
            }
            "string" => {
                let v = string_value(n, cx.src);
                let v = v
                    .trim_start_matches(['r', 'b', 'f', 'u', 'R', 'B', 'F', 'U'])
                    .trim_matches(|c| c == '"' || c == '\'');
                if dotted_re.is_match(v) {
                    cx.use_(owner, UseKind::Dotted(v.replace(':', ".")));
                } else if !v.is_empty() && v.len() < 80 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    // getattr(obj, "name"), signal names, callbacks named by string,
                    // and apps named in settings (INSTALLED_APPS = ["rest_framework"]).
                    cx.use_(owner, UseKind::Member(v.to_string()));
                    cx.use_(owner, UseKind::Name(v.to_string()));
                    cx.use_(owner, UseKind::Package(v.to_string()));
                }
            }
            _ => {}
        }
        let mut cursor = n.walk();
        for c in n.named_children(&mut cursor) {
            stack.push(c);
        }
    }
}

fn entries(idx: &mut Index, files: &Files, project: &Project) {
    let py: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let mut rules: Vec<(Regex, EntryMode, &str)> = vec![
        (
            Regex::new(r"(^|/)(test_[^/]*|[^/]*_test|conftest)\.py$|(^|/)tests?/").unwrap(),
            EntryMode::All,
            "test: pytest collects it",
        ),
        (
            Regex::new(r"(^|/)(__main__|manage|setup|wsgi|asgi|noxfile|fabfile|tasks)\.py$").unwrap(),
            EntryMode::Load,
            "entry script",
        ),
        (Regex::new(r"(^|/)(migrations|alembic)/").unwrap(), EntryMode::All, "migrations run by the framework"),
        (Regex::new(r"(^|/)docs?/conf\.py$").unwrap(), EntryMode::Load, "Sphinx config"),
        (Regex::new(r"\.pyi$").unwrap(), EntryMode::All, "type stub"),
    ];
    if project.django {
        rules.push((
            Regex::new(r"(^|/)(settings[^/]*|urls|routing)\.py$|(^|/)settings/").unwrap(),
            EntryMode::Load,
            "Django loads it",
        ));
        rules.push((
            Regex::new(r"(^|/)(admin|apps|models|signals|tasks|receivers|checks|context_processors|middleware|forms|serializers|views)\.py$|(^|/)(management/commands|templatetags)/").unwrap(),
            EntryMode::All,
            "Django discovers it by name",
        ));
    }
    let mut seen = HashSet::new();
    for p in &py {
        for (re, mode, why) in &rules {
            if re.is_match(p)
                && let Some(&id) = idx.by_path.get(p)
                && seen.insert(id)
            {
                idx.entry(id, *mode, *why);
                break;
            }
        }
    }
    // pyproject [project.scripts], [project.gui-scripts], entry points, poetry scripts: "pkg.mod:func".
    let script_re = crate::re!(r#"(?m)^\s*[\w.-]+\s*=\s*["']([A-Za-z_][\w.]*):([A-Za-z_]\w*)["']"#);
    let mut scripts = Vec::new();
    for c in script_re.captures_iter(&project.text) {
        scripts.push((c[1].to_string(), c[2].to_string()));
    }
    for (module, func) in scripts {
        if let Some(&f) = idx.py_modules.get(&module) {
            idx.entry(f, EntryMode::Load, "pyproject script entry point");
            idx.files[f].uses.push(Use { owner: None, kind: UseKind::Name(func) });
        }
    }
}
