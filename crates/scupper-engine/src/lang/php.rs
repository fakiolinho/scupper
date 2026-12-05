//! PHP (and Blade templates). Classes are found by fully qualified name, so no
//! PSR-4 mapping is needed: every project PHP file is indexed.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use regex::Regex;
use serde_json::Value;
use tree_sitter::{Node, Parser};

use crate::model::*;
use crate::walk::{self, Files, field, line, named_children, text};

pub fn is_source(path: &str) -> bool {
    path.ends_with(".php") && !path.ends_with(".blade.php")
}

pub struct Project {
    pub composer: Value,
    pub laravel: bool,
    /// A route file calls `Auth::routes()`, which routes the `Auth\*Controller`s with no mention of them.
    pub auth_routes: bool,
}

/// Does any file under `routes/` call `Auth::routes(`?
fn calls_auth_routes(root: &Path) -> bool {
    let mut stack = vec![root.join("routes")];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "php")
                && std::fs::read_to_string(&p).is_ok_and(|t| t.contains("Auth::routes("))
            {
                return true;
            }
        }
    }
    false
}

impl Project {
    pub fn load(root: &Path) -> Self {
        let composer: Value =
            walk::read(root, "composer.json").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let mut laravel = false;
        for key in ["require", "require-dev"] {
            if let Some(obj) = composer.get(key).and_then(|v| v.as_object()) {
                laravel |= obj.contains_key("laravel/framework") || obj.contains_key("laravel/lumen-framework");
            }
        }
        let auth_routes = laravel && calls_auth_routes(root);
        Project { composer, laravel, auth_routes }
    }
}

/// Members Laravel reads or calls by name (often through `property_exists` or naming conventions).
const LARAVEL_PROPERTIES: &[&str] = &[
    "redirectTo",
    "casts",
    "dates",
    "fillable",
    "guarded",
    "hidden",
    "visible",
    "appends",
    "with",
    "withCount",
    "table",
    "primaryKey",
    "keyType",
    "incrementing",
    "timestamps",
    "connection",
    "perPage",
    "touches",
    "dispatchesEvents",
    "observables",
    "dateFormat",
    "signature",
    "description",
    "name",
    "middleware",
    "middlewareGroups",
    "middlewareAliases",
    "routeMiddleware",
    "listen",
    "subscribe",
    "policies",
    "commands",
    "tries",
    "timeout",
    "queue",
    "backoff",
    "maxExceptions",
    "afterCommit",
    "deleteWhenMissingModels",
    "failOnTimeout",
    "namespace",
    "model",
    "rules",
    "messages",
    "stopOnFirstFailure",
    "redirect",
    "redirectRoute",
    "redirectAction",
    "errorBag",
    "dontReport",
    "dontFlash",
    "levels",
    "except",
    "addHttpCookie",
    "bootstrappers",
];

/// Methods Laravel calls on project classes by convention (middleware, jobs,
/// listeners, observers, policies, form requests, mailables, notifications, resources).
const LARAVEL_METHODS: &[&str] = &[
    "handle",
    "terminate",
    "failed",
    "middleware",
    "retryUntil",
    "uniqueId",
    "uniqueFor",
    "backoff",
    "tags",
    "shouldQueue",
    "subscribe",
    "viaConnection",
    "viaQueue",
    "withDelay",
    "retrieved",
    "creating",
    "created",
    "updating",
    "updated",
    "saving",
    "saved",
    "deleting",
    "deleted",
    "trashed",
    "forceDeleting",
    "forceDeleted",
    "restoring",
    "restored",
    "replicating",
    "before",
    "after",
    "viewAny",
    "view",
    "create",
    "update",
    "delete",
    "restore",
    "forceDelete",
    "authorize",
    "rules",
    "messages",
    "attributes",
    "prepareForValidation",
    "passedValidation",
    "failedValidation",
    "withValidator",
    "validated",
    "build",
    "content",
    "envelope",
    "attachments",
    "headers",
    "via",
    "toMail",
    "toArray",
    "toDatabase",
    "toBroadcast",
    "toVonage",
    "toSlack",
    "broadcastOn",
    "broadcastAs",
    "broadcastWith",
    "broadcastWhen",
    "with",
    "withResponse",
    "toResponse",
    "render",
    "report",
    "register",
    "boot",
    "schedule",
    "commands",
    "map",
    "collection",
    "headings",
    "model",
    "definition",
    "configure",
    "run",
    "up",
    "down",
];

fn laravel_keep(kind: DeclKind, name: &str) -> Option<&'static str> {
    match kind {
        DeclKind::Method if LARAVEL_METHODS.contains(&name) => Some("Laravel calls this method by convention"),
        DeclKind::Property if LARAVEL_PROPERTIES.contains(&name) => Some("Laravel reads this property by name"),
        DeclKind::Method if crate::re!(r"^(boot|initialize)[A-Z]\w*$").is_match(name) => {
            Some("Eloquent calls boot<Trait>/initialize<Trait> by name")
        }
        DeclKind::Method if crate::re!(r"^scope[A-Z]\w*$").is_match(name) => Some("Eloquent local scope"),
        DeclKind::Method if crate::re!(r"^[gs]et[A-Z]\w*Attribute$").is_match(name) => {
            Some("Eloquent accessor or mutator")
        }
        _ => None,
    }
}

struct Ctx<'a> {
    idx: &'a mut Index,
    project: &'a Project,
    file: usize,
    path: String,
    src: &'a str,
    namespace: String,
    aliases: HashMap<String, String>,
    /// The class `$this`/`self`/`static` mean here (none in traits: they mean the user).
    this_class: Option<String>,
    parent_class: Option<String>,
    /// Declared property types of the current class: `private Foo $repo` -> `Foo`.
    prop_types: HashMap<String, String>,
    /// Variables whose class is certain in the current method.
    vars: HashMap<String, String>,
}

impl Ctx<'_> {
    fn use_(&mut self, owner: Option<usize>, kind: UseKind) {
        self.idx.files[self.file].uses.push(Use { owner, kind });
    }

    /// A class name as written -> fully qualified name.
    fn resolve(&self, name: &str) -> String {
        if let Some(abs) = name.strip_prefix('\\') {
            return abs.to_string();
        }
        let (first, rest) = match name.split_once('\\') {
            Some((f, r)) => (f, Some(r)),
            None => (name, None),
        };
        if let Some(full) = self.aliases.get(&first.to_lowercase()) {
            return match rest {
                Some(r) => format!("{full}\\{r}"),
                None => full.clone(),
            };
        }
        if self.namespace.is_empty() { name.to_string() } else { format!("{}\\{}", self.namespace, name) }
    }

    fn decl(&mut self, node: Node, name: &str, kind: DeclKind, parent: Option<usize>) -> usize {
        let fqn = if parent.is_none() { Some(self.resolve(name)) } else { None };
        let qual = match parent {
            Some(p) => format!("{}::{}", self.idx.decls[p].fqn.clone().unwrap_or_default(), name),
            None => fqn.clone().unwrap_or_default(),
        };
        let keep = if parent.is_some() {
            if name.starts_with("__") {
                Some("magic method: PHP calls it implicitly".to_string())
            } else if self.project.laravel {
                laravel_keep(kind, name).map(str::to_string)
            } else {
                None
            }
        } else {
            None
        };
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
            fqn,
            members: Vec::new(),
            shared: false,
            export_kw: None,
            body_len: 0,
        })
    }
}

fn parser() -> Parser {
    let mut p = Parser::new();
    p.set_language(&tree_sitter_php::LANGUAGE_PHP.into()).expect("grammar loads");
    p
}

pub fn index(idx: &mut Index, root: &Path, files: &Files, project: &Project) {
    let php: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let ids: Vec<usize> = php.iter().map(|p| idx.add_file(p.clone(), Lang::Php)).collect();
    let mut parser = parser();
    let mut scripts = Vec::new();
    for (path, &id) in php.iter().zip(&ids) {
        let Some(src) = walk::read(root, path) else { continue };
        idx.files[id].lines = src.lines().count();
        let Some(tree) = parser.parse(&src, None) else { continue };
        if tree.root_node().has_error() {
            idx.files[id].parse_errors = true;
        }
        let mut cx = Ctx {
            idx,
            project,
            file: id,
            path: path.clone(),
            src: &src,
            namespace: String::new(),
            aliases: HashMap::new(),
            this_class: None,
            parent_class: None,
            prop_types: HashMap::new(),
            vars: HashMap::new(),
        };
        if program(&mut cx, tree.root_node()) {
            scripts.push(id);
        }
    }
    for id in scripts {
        idx.entry(id, EntryMode::Load, "PHP script: runs top-level code");
    }
    blade(idx, root, files);
    entries(idx, files, project);
}

/// Returns true if the file has top-level code besides declarations (a script).
fn program(cx: &mut Ctx, root: Node) -> bool {
    let mut script = false;
    for stmt in named_children(root) {
        script |= statement(cx, stmt);
    }
    script
}

fn statement(cx: &mut Ctx, node: Node) -> bool {
    match node.kind() {
        "php_tag" | "text_interpolation" | "comment" | "declare_statement" => false,
        "namespace_definition" => {
            cx.namespace = field(node, "name").map(|n| text(n, cx.src).to_string()).unwrap_or_default();
            cx.aliases.clear();
            let mut script = false;
            if let Some(body) = field(node, "body") {
                for s in named_children(body) {
                    script |= statement(cx, s);
                }
            }
            script
        }
        "namespace_use_declaration" => {
            use_declaration(cx, node);
            false
        }
        "class_declaration" | "interface_declaration" | "trait_declaration" | "enum_declaration" => {
            class_like(cx, node);
            false
        }
        "function_definition" => {
            let Some(name) = field(node, "name") else { return false };
            let d = cx.decl(node, text(name, cx.src), DeclKind::Function, None);
            collect(cx, node, Some(d));
            false
        }
        "expression_statement" | "if_statement" | "echo_statement" | "return_statement" | "require_once_expression" => {
            collect(cx, node, None);
            true
        }
        _ => {
            collect(cx, node, None);
            !matches!(node.kind(), "const_declaration")
        }
    }
}

fn use_declaration(cx: &mut Ctx, node: Node) {
    let mut prefix = String::new();
    for c in named_children(node) {
        match c.kind() {
            "namespace_name" | "qualified_name" | "name" if field(node, "body").is_some() => {
                prefix = text(c, cx.src).trim_start_matches('\\').to_string();
            }
            "namespace_use_clause" => add_alias(cx, c, ""),
            "namespace_use_group" => {
                for clause in named_children(c) {
                    if clause.kind() == "namespace_use_clause" {
                        add_alias(cx, clause, &prefix);
                    }
                }
            }
            _ => {}
        }
    }
}

fn add_alias(cx: &mut Ctx, clause: Node, prefix: &str) {
    let parts: Vec<Node> = named_children(clause);
    let Some(target) = parts.iter().find(|p| matches!(p.kind(), "qualified_name" | "name" | "namespace_name")) else {
        return;
    };
    let name = text(*target, cx.src).trim_start_matches('\\').to_string();
    let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}\\{name}") };
    let alias = field(clause, "alias")
        .map(|a| text(a, cx.src).to_string())
        .unwrap_or_else(|| full.rsplit('\\').next().unwrap_or(&full).to_string());
    cx.aliases.insert(alias.to_lowercase(), full.clone());
    // A `use` alone doesn't make a class used; references to the alias do.
}

fn class_like(cx: &mut Ctx, node: Node) {
    let kind = match node.kind() {
        "interface_declaration" => DeclKind::Interface,
        "trait_declaration" => DeclKind::Trait,
        "enum_declaration" => DeclKind::Enum,
        _ => DeclKind::Class,
    };
    let Some(name) = field(node, "name") else { return };
    let d = cx.decl(node, text(name, cx.src), kind, None);
    cx.this_class = if kind == DeclKind::Trait { None } else { cx.idx.decls[d].fqn.clone() };
    cx.parent_class = None;
    cx.prop_types.clear();
    for c in named_children(node) {
        match c.kind() {
            "base_clause" => {
                if let Some(b) = named_children(c).into_iter().find(|b| matches!(b.kind(), "name" | "qualified_name")) {
                    cx.parent_class = Some(cx.resolve(text(b, cx.src)));
                }
            }
            "declaration_list" | "enum_declaration_list" => property_types(cx, c),
            _ => {}
        }
    }
    for c in named_children(node) {
        match c.kind() {
            "base_clause" | "class_interface_clause" => {
                for b in named_children(c) {
                    if matches!(b.kind(), "name" | "qualified_name") {
                        let fqn = cx.resolve(text(b, cx.src));
                        cx.idx.decls[d].bases.push(Base::Fqn(fqn.clone()));
                        cx.use_(Some(d), UseKind::Class(fqn));
                    }
                }
            }
            "declaration_list" | "enum_declaration_list" => {
                for m in named_children(c) {
                    member(cx, m, d);
                }
            }
            "attribute_list" => collect(cx, c, Some(d)),
            _ => {}
        }
    }
    cx.this_class = None;
    cx.parent_class = None;
    cx.prop_types.clear();
}

/// A declared type naming exactly one class (`Foo`, `?Foo`), resolved; `None` otherwise.
fn class_type(cx: &Ctx, ty: Node) -> Option<String> {
    let named = match ty.kind() {
        "named_type" => ty,
        "optional_type" => named_children(ty).into_iter().find(|n| n.kind() == "named_type")?,
        _ => return None,
    };
    let n = named_children(named).into_iter().find(|n| matches!(n.kind(), "name" | "qualified_name"))?;
    let raw = text(n, cx.src);
    match raw.to_lowercase().as_str() {
        "self" | "static" => cx.this_class.clone(),
        "parent" => cx.parent_class.clone(),
        _ => Some(cx.resolve(raw)),
    }
}

/// Typed properties of a class body, including promoted constructor parameters.
fn property_types(cx: &mut Ctx, body: Node) {
    for m in named_children(body) {
        match m.kind() {
            "property_declaration" => {
                let Some(t) = field(m, "type").and_then(|t| class_type(cx, t)) else { continue };
                for el in named_children(m).into_iter().filter(|e| e.kind() == "property_element") {
                    if let Some(var) = field(el, "name") {
                        cx.prop_types.insert(text(var, cx.src).trim_start_matches('$').to_string(), t.clone());
                    }
                }
            }
            "method_declaration" => {
                let Some(params) = field(m, "parameters") else { continue };
                for p in named_children(params) {
                    if p.kind() == "property_promotion_parameter"
                        && let (Some(t), Some(var)) =
                            (field(p, "type").and_then(|t| class_type(cx, t)), field(p, "name"))
                    {
                        cx.prop_types.insert(text(var, cx.src).trim_start_matches('$').to_string(), t);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Variables of a method whose class is certain: typed parameters never written to,
/// and variables written exactly once, by `$x = new Foo(...)`.
fn method_vars(cx: &Ctx, method: Node) -> HashMap<String, String> {
    let mut params: HashMap<String, Option<String>> = HashMap::new();
    if let Some(ps) = field(method, "parameters") {
        for p in named_children(ps) {
            if matches!(p.kind(), "simple_parameter" | "property_promotion_parameter")
                && let Some(var) = field(p, "name")
            {
                let ty = field(p, "type").and_then(|t| class_type(cx, t));
                params.insert(text(var, cx.src).to_string(), ty);
            }
        }
    }
    // Every write to a variable, anywhere in the body (closures included, to be safe).
    let mut writes: HashMap<String, Vec<Option<String>>> = HashMap::new();
    let mut stack: Vec<Node> = field(method, "body").into_iter().collect();
    while let Some(n) = stack.pop() {
        match n.kind() {
            "assignment_expression" => {
                if let Some(left) = field(n, "left")
                    && left.kind() == "variable_name"
                {
                    let created =
                        field(n, "right").filter(|r| r.kind() == "object_creation_expression").and_then(|r| {
                            let c = named_children(r)
                                .into_iter()
                                .find(|c| matches!(c.kind(), "name" | "qualified_name"))?;
                            Some(cx.resolve(text(c, cx.src)))
                        });
                    writes.entry(text(left, cx.src).to_string()).or_default().push(created);
                } else if let Some(left) = field(n, "left") {
                    mark_written(cx, left, &mut writes);
                }
            }
            "augmented_assignment_expression" | "reference_assignment_expression" => {
                if let Some(left) = field(n, "left") {
                    mark_written(cx, left, &mut writes);
                }
            }
            // The loop's key and value (not its body), the caught exception.
            "foreach_statement" => {
                let body = field(n, "body").map(|b| b.id());
                for c in named_children(n).into_iter().skip(1).filter(|c| Some(c.id()) != body) {
                    mark_written(cx, c, &mut writes);
                }
            }
            "catch_clause" => {
                if let Some(v) = field(n, "name") {
                    mark_written(cx, v, &mut writes);
                }
            }
            "global_declaration" | "static_variable_declaration" | "by_ref" | "list_literal" | "unset_statement" => {
                mark_written(cx, n, &mut writes);
            }
            _ => {}
        }
        let mut cursor = n.walk();
        for c in n.named_children(&mut cursor) {
            stack.push(c);
        }
    }
    let mut vars = HashMap::new();
    for (name, ty) in params {
        if let Some(ty) = ty
            && !writes.contains_key(&name)
        {
            vars.insert(name, ty);
        }
    }
    for (name, w) in writes {
        if let [Some(ty)] = w.as_slice()
            && !vars.contains_key(&name)
            && name != "$this"
        {
            vars.insert(name, ty.clone());
        }
    }
    // A variable also written by a foreach, catch, list() etc. was marked with `None` there.
    vars
}

fn mark_written(cx: &Ctx, node: Node, writes: &mut HashMap<String, Vec<Option<String>>>) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.kind() == "variable_name" {
            let w = writes.entry(text(n, cx.src).to_string()).or_default();
            w.push(None);
            w.push(None);
        }
        let mut cursor = n.walk();
        for c in n.named_children(&mut cursor) {
            stack.push(c);
        }
    }
}

/// The certain class of an object expression, if any.
fn receiver(cx: &Ctx, obj: Node, in_closure: bool) -> Option<String> {
    match obj.kind() {
        "variable_name" if !in_closure => {
            let v = text(obj, cx.src);
            if v == "$this" { cx.this_class.clone() } else { cx.vars.get(v).cloned() }
        }
        "member_access_expression" if !in_closure => {
            let o = field(obj, "object")?;
            let n = field(obj, "name").filter(|n| n.kind() == "name")?;
            if o.kind() == "variable_name" && text(o, cx.src) == "$this" && cx.this_class.is_some() {
                cx.prop_types.get(text(n, cx.src)).cloned()
            } else {
                None
            }
        }
        "object_creation_expression" => {
            let c = named_children(obj).into_iter().find(|c| matches!(c.kind(), "name" | "qualified_name"))?;
            Some(cx.resolve(text(c, cx.src)))
        }
        "parenthesized_expression" => receiver(cx, named_children(obj).into_iter().next()?, in_closure),
        _ => None,
    }
}

/// The certain class of a `X::` scope, if any.
fn scope(cx: &Ctx, sc: Node, in_closure: bool) -> Option<String> {
    match sc.kind() {
        // A closure's scope can be rebound (Laravel macros), so `self`/`static` there aren't certain.
        "relative_scope" if !in_closure => match text(sc, cx.src).to_lowercase().as_str() {
            "self" | "static" => cx.this_class.clone(),
            "parent" => cx.parent_class.clone(),
            _ => None,
        },
        "name" | "qualified_name" => {
            let raw = text(sc, cx.src);
            if matches!(raw.to_lowercase().as_str(), "self" | "static" | "parent") {
                None
            } else {
                Some(cx.resolve(raw))
            }
        }
        _ => receiver(cx, sc, in_closure),
    }
}

fn member(cx: &mut Ctx, node: Node, class: usize) {
    match node.kind() {
        "method_declaration" => {
            let Some(name) = field(node, "name") else { return };
            let name = text(name, cx.src).to_string();
            let m = cx.decl(node, &name, DeclKind::Method, Some(class));
            // Promoted constructor properties are properties of the class.
            if let Some(params) = field(node, "parameters") {
                for p in named_children(params) {
                    if p.kind() == "property_promotion_parameter"
                        && let Some(var) = field(p, "name")
                    {
                        let pname = text(var, cx.src).trim_start_matches('$').to_string();
                        let d = cx.decl(p, &pname, DeclKind::Property, Some(class));
                        // Removing it would change the constructor's signature.
                        cx.idx.decls[d].shared = true;
                    }
                }
            }
            cx.vars = method_vars(cx, node);
            collect(cx, node, Some(m));
            cx.vars.clear();
        }
        "property_declaration" => {
            let elements = named_children(node).into_iter().filter(|e| e.kind() == "property_element").count();
            for el in named_children(node).into_iter().filter(|e| e.kind() == "property_element") {
                if let Some(var) = field(el, "name") {
                    let pname = text(var, cx.src).trim_start_matches('$').to_string();
                    let p = cx.decl(node, &pname, DeclKind::Property, Some(class));
                    cx.idx.decls[p].shared = elements > 1;
                    collect(cx, el, Some(p));
                }
            }
            for t in named_children(node).into_iter().filter(|e| e.kind() != "property_element") {
                collect(cx, t, Some(class));
            }
        }
        "const_declaration" => {
            let elements = named_children(node).into_iter().filter(|e| e.kind() == "const_element").count();
            for el in named_children(node).into_iter().filter(|e| e.kind() == "const_element") {
                if let Some(n) = named_children(el).into_iter().find(|n| n.kind() == "name") {
                    let c = cx.decl(node, text(n, cx.src), DeclKind::Constant, Some(class));
                    cx.idx.decls[c].shared = elements > 1;
                    collect(cx, el, Some(c));
                }
            }
        }
        "enum_case" => {
            if let Some(n) = field(node, "name") {
                let c = cx.decl(node, text(n, cx.src), DeclKind::EnumCase, Some(class));
                collect(cx, node, Some(c));
            }
        }
        "use_declaration" => {
            // Traits: the class uses them, and they act as bases for member lookups.
            for n in named_children(node) {
                if matches!(n.kind(), "name" | "qualified_name") {
                    let fqn = cx.resolve(text(n, cx.src));
                    cx.idx.decls[class].bases.push(Base::Fqn(fqn.clone()));
                    cx.use_(Some(class), UseKind::Class(fqn));
                }
            }
        }
        _ => collect(cx, node, Some(class)),
    }
}

/// Parents whose `name`/`qualified_name` children name a class.
const CLASS_CONTEXTS: &[&str] = &[
    "named_type",
    "object_creation_expression",
    "class_constant_access_expression",
    "scoped_call_expression",
    "scoped_property_access_expression",
    "binary_expression",
    "catch_clause",
    "type_list",
    "attribute",
    "instanceof_expression",
    "union_type",
    "intersection_type",
    "optional_type",
    "base_clause",
    "class_interface_clause",
];

fn collect(cx: &mut Ctx, node: Node, owner: Option<usize>) {
    let mut stack = vec![(node, false)];
    while let Some((n, in_closure)) = stack.pop() {
        match n.kind() {
            "member_call_expression"
            | "nullsafe_member_call_expression"
            | "member_access_expression"
            | "nullsafe_member_access_expression" => {
                if let Some(name) = field(n, "name")
                    && name.kind() == "name"
                {
                    let ty = field(n, "object").and_then(|o| receiver(cx, o, in_closure));
                    member_use(cx, owner, ty, text(name, cx.src).to_string(), n);
                }
            }
            "scoped_call_expression" | "scoped_property_access_expression" => {
                if let Some(name) = field(n, "name") {
                    let ty = field(n, "scope").and_then(|sc| scope(cx, sc, in_closure));
                    member_use(cx, owner, ty, text(name, cx.src).trim_start_matches('$').to_string(), n);
                }
            }
            "class_constant_access_expression" => {
                let parts = named_children(n);
                if let [sc, last] = parts.as_slice()
                    && last.kind() == "name"
                {
                    let ty = scope(cx, *sc, in_closure);
                    member_use(cx, owner, ty, text(*last, cx.src).to_string(), n);
                } else if let Some(last) = parts.last()
                    && last.kind() == "name"
                {
                    cx.use_(owner, UseKind::Member(text(*last, cx.src).to_string()));
                }
            }
            "function_call_expression" => {
                if let Some(f) = field(n, "function")
                    && matches!(f.kind(), "name" | "qualified_name")
                {
                    let name = text(f, cx.src).rsplit('\\').next().unwrap_or("").to_string();
                    cx.use_(owner, UseKind::Name(name));
                }
            }
            "name" | "qualified_name" => {
                if let Some(p) = n.parent()
                    && CLASS_CONTEXTS.contains(&p.kind())
                {
                    let raw = text(n, cx.src);
                    if !matches!(raw.to_lowercase().as_str(), "self" | "static" | "parent") {
                        let fqn = cx.resolve(raw);
                        cx.use_(owner, UseKind::Class(fqn));
                    }
                }
                if n.kind() == "qualified_name" {
                    continue;
                }
            }
            "string" | "encapsed_string" | "string_content" if n.kind() != "string_content" => {
                let raw = text(n, cx.src);
                let v = raw.trim_matches(|c| c == '\'' || c == '"');
                string_use(cx, v, owner);
            }
            "require_expression" | "require_once_expression" | "include_expression" | "include_once_expression" => {
                include(cx, n, owner);
            }
            _ => {}
        }
        let closure = in_closure || matches!(n.kind(), "anonymous_function" | "arrow_function" | "anonymous_class");
        let mut cursor = n.walk();
        for c in n.named_children(&mut cursor) {
            stack.push((c, closure));
        }
    }
}

fn member_use(cx: &mut Ctx, owner: Option<usize>, ty: Option<String>, name: String, at: Node) {
    match ty {
        Some(class) => cx.use_(owner, UseKind::TypedMember { class, name, line: line(at) }),
        None => cx.use_(owner, UseKind::Member(name)),
    }
}

fn string_use(cx: &mut Ctx, v: &str, owner: Option<usize>) {
    let v = v.replace("\\\\", "\\");
    if let Some((cls, method)) = v.split_once('@') {
        // Laravel 'Controller@method' routes; the namespace comes from route groups.
        if is_ident_path(cls) && is_ident(method) {
            let short = cls.rsplit('\\').next().unwrap_or(cls).to_string();
            cx.use_(owner, UseKind::ClassShort(short));
            cx.use_(owner, UseKind::Member(method.to_string()));
            return;
        }
    }
    if v.contains('\\') && is_ident_path(&v) {
        cx.use_(owner, UseKind::Class(v.trim_start_matches('\\').to_string()));
    } else if is_ident(&v) {
        // Callables ([$obj, 'method']), events, config keys: may name a member.
        cx.use_(owner, UseKind::Member(v.clone()));
        if v.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            cx.use_(owner, UseKind::ClassShort(v.clone()));
        }
    }
}

fn include(cx: &mut Ctx, n: Node, owner: Option<usize>) {
    let raw = text(n, cx.src);
    let re = crate::re!(r#"['"]([^'"]+\.php)['"]"#);
    if let Some(c) = re.captures(raw) {
        let rel = c[1].trim_start_matches('/');
        let from_dir = walk::parent_dir(&cx.path);
        for candidate in [walk::join(&from_dir, rel), walk::normalize(rel)] {
            if let Some(&t) = cx.idx.by_path.get(&candidate) {
                cx.use_(owner, UseKind::File(t));
                break;
            }
        }
    }
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 80
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_ident_path(s: &str) -> bool {
    let s = s.trim_start_matches('\\');
    !s.is_empty() && s.split('\\').all(is_ident)
}

/// Blade templates: class names, members and helper calls they use.
fn blade(idx: &mut Index, root: &Path, files: &Files) {
    let class_re = crate::re!(r"\\?([A-Z]\w*(?:\\[A-Z]\w*)+)|\b([A-Z]\w*)::");
    let member_re = crate::re!(r"(?:->|::)\$?(\w+)");
    let var_re = crate::re!(r"\$(\w+)");
    let func_re = crate::re!(r"\b([a-z_]\w*)\s*\(");
    let component_re = crate::re!(r"<x-([\w.-]+)");
    let mut page = 0;
    for path in files.paths.iter().filter(|p| p.ends_with(".blade.php")) {
        let Some(src) = walk::read(root, path) else { continue };
        let id = idx.add_file(path.clone(), Lang::Php);
        idx.files[id].lines = src.lines().count();
        let mut uses = HashSet::new();
        for c in class_re.captures_iter(&src) {
            if let Some(full) = c.get(1) {
                uses.insert((0, full.as_str().to_string()));
            } else if let Some(short) = c.get(2) {
                uses.insert((1, short.as_str().to_string()));
            }
        }
        for c in member_re.captures_iter(&src) {
            uses.insert((2, c[1].to_string()));
        }
        // Public properties of mailables and components become `$name` in the view.
        for c in var_re.captures_iter(&src) {
            uses.insert((2, c[1].to_string()));
        }
        for c in func_re.captures_iter(&src) {
            uses.insert((3, c[1].to_string()));
        }
        for c in component_re.captures_iter(&src) {
            let pascal: String = c[1]
                .split(['-', '.'])
                .map(|w| {
                    let mut ch = w.chars();
                    ch.next().map(|f| f.to_ascii_uppercase().to_string() + ch.as_str()).unwrap_or_default()
                })
                .collect();
            uses.insert((1, pascal));
        }
        for (k, v) in uses {
            let kind = match k {
                0 => UseKind::Class(v),
                1 => UseKind::ClassShort(v),
                2 => UseKind::Member(v),
                _ => UseKind::Name(v),
            };
            idx.files[id].uses.push(Use { owner: None, kind });
        }
        idx.entry(id, EntryMode::Load, "Blade template");
        page += 1;
    }
    let _ = page;
}

fn entries(idx: &mut Index, files: &Files, project: &Project) {
    let php: Vec<String> = files.paths.iter().filter(|p| is_source(p)).cloned().collect();
    let mut rules: Vec<(Regex, EntryMode, &str)> = vec![
        (Regex::new(r"(^|/)tests?/").unwrap(), EntryMode::All, "test: the test runner loads it"),
        (Regex::new(r"(^|/)(index|artisan|server)\.php$|^artisan$").unwrap(), EntryMode::Load, "front controller"),
    ];
    if project.laravel {
        for (pattern, mode, why) in [
            (r"^routes/", EntryMode::Load, "Laravel route file"),
            (r"^config/", EntryMode::Load, "Laravel config file"),
            (r"^bootstrap/", EntryMode::Load, "Laravel bootstrap file"),
            (r"^database/", EntryMode::All, "Laravel migration, seeder or factory"),
            (r"^app/Providers/", EntryMode::All, "Laravel service provider"),
            (r"^app/(Console|Http)/Kernel\.php$", EntryMode::All, "Laravel kernel"),
            (r"^app/Exceptions/Handler\.php$", EntryMode::All, "Laravel exception handler"),
            (r"^app/Console/Commands/", EntryMode::All, "Laravel auto-registers console commands"),
            (r"^app/Listeners/", EntryMode::All, "Laravel event discovery"),
            (r"^app/Policies/", EntryMode::All, "Laravel discovers policies by name"),
            (r"^app/View/Components/", EntryMode::All, "Blade component class"),
        ] {
            rules.push((Regex::new(pattern).unwrap(), mode, why));
        }
        if project.auth_routes {
            rules.push((
                Regex::new(r"^app/Http/Controllers/Auth/").unwrap(),
                EntryMode::All,
                "routed by `Auth::routes()` (laravel/ui)",
            ));
        }
    }
    for p in &php {
        for (re, mode, why) in &rules {
            if re.is_match(p)
                && let Some(&id) = idx.by_path.get(p)
            {
                idx.entry(id, *mode, *why);
                break;
            }
        }
    }
    // composer.json: autoloaded files and binaries always run.
    let mut extra = Vec::new();
    if let Some(files_list) = project.composer.pointer("/autoload/files").and_then(|v| v.as_array()) {
        extra.extend(files_list.iter().filter_map(|v| v.as_str().map(str::to_string)));
    }
    if let Some(bins) = project.composer.get("bin").and_then(|v| v.as_array()) {
        extra.extend(bins.iter().filter_map(|v| v.as_str().map(str::to_string)));
    }
    for e in extra {
        if let Some(&id) = idx.by_path.get(&walk::normalize(&e)) {
            idx.entry(id, EntryMode::All, "composer.json autoload file or binary");
        }
    }
}
