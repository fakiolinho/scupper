//! Whole-graph reachability, like Meta's SCARF: start from entry points, follow
//! uses, and whatever is never reached is dead, cycles included.
//!
//! Precision over recall: every rule here errs towards "alive". A member is
//! alive if anything alive mentions its name; a class with a base outside the
//! project keeps all its members (the framework may call any of them).

use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::*;

pub struct Reach<'a> {
    idx: &'a Index,
    pub live_file: Vec<bool>,
    pub live_decl: Vec<bool>,
    /// Exports requested from another file (TS), so not "only used locally".
    pub ext_used: Vec<bool>,
    pub public_file: Vec<bool>,
    /// Why each entry file is alive.
    pub entry_reason: HashMap<usize, String>,
    /// Packages imported by live code, per language (by import name).
    pub packages: HashSet<(Lang, String)>,
    /// PHP classes named by live code (lowercase FQNs, resolved or not).
    pub php_classes: HashSet<String>,
    member_pool: HashSet<String>,
    /// `(class, member name)` reached by a typed access: alive once the class is.
    typed_pool: HashSet<(usize, String)>,
    /// PHP class-likes: project parents (bases, interfaces, traits) and children.
    parents: HashMap<usize, Vec<usize>>,
    children: HashMap<usize, Vec<usize>>,
    module_files: HashSet<usize>,
    queue: VecDeque<Work>,
    uses_of_decl: Vec<Vec<(usize, usize)>>,
    module_uses: Vec<Vec<usize>>,
    members_by_name: HashMap<String, Vec<usize>>,
    php_functions: HashMap<String, Vec<usize>>,
    fqn: HashMap<String, Vec<usize>>,
    short: HashMap<String, Vec<usize>>,
    external_memo: HashMap<usize, bool>,
}

enum Work {
    File(usize),
    Decl(usize),
}

impl<'a> Reach<'a> {
    pub fn new(idx: &'a Index) -> Self {
        let mut uses_of_decl = vec![Vec::new(); idx.decls.len()];
        let mut module_uses = vec![Vec::new(); idx.files.len()];
        for (f, file) in idx.files.iter().enumerate() {
            for (u, use_) in file.uses.iter().enumerate() {
                match use_.owner {
                    Some(d) => uses_of_decl[d].push((f, u)),
                    None => module_uses[f].push(u),
                }
            }
        }
        let mut members_by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut php_functions: HashMap<String, Vec<usize>> = HashMap::new();
        let mut fqn: HashMap<String, Vec<usize>> = HashMap::new();
        let mut short: HashMap<String, Vec<usize>> = HashMap::new();
        for (id, d) in idx.decls.iter().enumerate() {
            if d.kind.is_member() {
                members_by_name.entry(d.name.clone()).or_default().push(id);
            }
            if idx.files[d.file].lang == Lang::Php && d.parent.is_none() {
                if d.kind == DeclKind::Function {
                    php_functions.entry(d.name.to_lowercase()).or_default().push(id);
                }
                if let Some(q) = &d.fqn {
                    fqn.entry(q.to_lowercase()).or_default().push(id);
                }
                if d.kind.is_class_like() {
                    short.entry(d.name.to_lowercase()).or_default().push(id);
                }
            }
        }
        let mut parents: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        for (id, d) in idx.decls.iter().enumerate() {
            if !d.kind.is_class_like() || idx.files[d.file].lang != Lang::Php {
                continue;
            }
            for b in &d.bases {
                if let Base::Fqn(q) = b {
                    for &t in fqn.get(&q.trim_start_matches('\\').to_lowercase()).map(Vec::as_slice).unwrap_or(&[]) {
                        if idx.decls[t].kind.is_class_like() && t != id {
                            parents.entry(id).or_default().push(t);
                            children.entry(t).or_default().push(id);
                        }
                    }
                }
            }
        }
        Reach {
            idx,
            typed_pool: HashSet::new(),
            parents,
            children,
            live_file: vec![false; idx.files.len()],
            live_decl: vec![false; idx.decls.len()],
            ext_used: vec![false; idx.decls.len()],
            public_file: vec![false; idx.files.len()],
            entry_reason: HashMap::new(),
            packages: HashSet::new(),
            php_classes: HashSet::new(),
            member_pool: HashSet::new(),
            module_files: HashSet::new(),
            queue: VecDeque::new(),
            uses_of_decl,
            module_uses,
            members_by_name,
            php_functions,
            fqn,
            short,
            external_memo: HashMap::new(),
        }
    }

    pub fn run(&mut self) {
        for (f, mode, why) in self.idx.entries.clone() {
            self.entry_reason.entry(f).or_insert(why);
            self.file(f);
            match mode {
                EntryMode::Load => {}
                EntryMode::All => {
                    for ids in self.idx.files[f].top.values() {
                        for &d in ids {
                            self.decl(d, true);
                        }
                    }
                }
                EntryMode::Public => {
                    self.public_file[f] = true;
                    self.all_exports(f, &mut HashSet::new());
                }
            }
        }
        while let Some(w) = self.queue.pop_front() {
            match w {
                Work::File(f) => {
                    for &u in &self.module_uses[f].clone() {
                        self.apply(f, u);
                    }
                    // Registered by a decorator or a convention: alive whenever the module runs.
                    let idx = self.idx;
                    for &d in idx.files[f].top.values().flatten() {
                        if idx.decls[d].keep.is_some() {
                            self.decl(d, false);
                        }
                    }
                }
                Work::Decl(d) => self.process_decl(d),
            }
        }
    }

    fn file(&mut self, f: usize) {
        if !self.live_file[f] {
            self.live_file[f] = true;
            self.queue.push_back(Work::File(f));
        }
    }

    fn decl(&mut self, d: usize, external: bool) {
        if external {
            self.ext_used[d] = true;
        }
        if !self.live_decl[d] {
            self.live_decl[d] = true;
            let file = self.idx.decls[d].file;
            self.file(file);
            if let Some(p) = self.idx.decls[d].parent {
                self.decl(p, false);
            }
            self.queue.push_back(Work::Decl(d));
        }
    }

    fn process_decl(&mut self, d: usize) {
        for (f, u) in self.uses_of_decl[d].clone() {
            self.apply(f, u);
        }
        let idx = self.idx;
        let decl = &idx.decls[d];
        if decl.kind.is_class_like() {
            let external = self.is_external_rooted(d);
            for &m in &decl.members {
                let member = &idx.decls[m];
                if external
                    || member.keep.is_some()
                    || self.member_pool.contains(&member.name)
                    || self.typed_pool.contains(&(d, member.name.clone()))
                {
                    self.decl(m, false);
                }
            }
            if external {
                // Trait methods become the class's methods, and may override framework ones.
                for base in &decl.bases {
                    if let Base::Fqn(q) = base {
                        for t in self.fqn.get(&q.trim_start_matches('\\').to_lowercase()).cloned().unwrap_or_default() {
                            if idx.decls[t].kind == DeclKind::Trait {
                                self.decl(t, false);
                                for &m in &idx.decls[t].members {
                                    self.decl(m, false);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn apply(&mut self, f: usize, u: usize) {
        let kind = self.idx.files[f].uses[u].kind.clone();
        match kind {
            UseKind::Import(None, _) => {}
            UseKind::Import(Some(t), what) => {
                self.file(t);
                match what {
                    ImportWhat::Named(names) => {
                        for n in names {
                            self.export(t, &n, &mut HashSet::new());
                        }
                    }
                    ImportWhat::Default => {
                        self.export(t, "default", &mut HashSet::new());
                    }
                    ImportWhat::All => self.all_exports(t, &mut HashSet::new()),
                    ImportWhat::Module => self.module_import(t),
                    ImportWhat::SideEffect => {}
                }
            }
            UseKind::Name(n) => {
                let lang = self.idx.files[f].lang;
                if lang == Lang::Php {
                    for d in self.php_functions.get(&n.to_lowercase()).cloned().unwrap_or_default() {
                        self.decl(d, true);
                    }
                } else if let Some(ids) = self.idx.files[f].top.get(&n) {
                    for &d in &ids.clone() {
                        self.decl(d, false);
                    }
                }
            }
            UseKind::Member(n) => self.member(&n),
            UseKind::TypedMember { class, name, .. } => match self.typed_targets(&class, &name) {
                Some(classes) => {
                    for c in classes {
                        if self.typed_pool.insert((c, name.clone())) && self.live_decl[c] {
                            for &m in &self.idx.decls[c].members.clone() {
                                if self.idx.decls[m].name == name {
                                    self.decl(m, false);
                                }
                            }
                        }
                    }
                }
                None => self.member(&name),
            },
            UseKind::Package(p) => {
                self.packages.insert((self.idx.files[f].lang, p));
            }
            UseKind::Class(q) => {
                let q = q.trim_start_matches('\\').to_lowercase();
                self.php_classes.insert(q.clone());
                for d in self.fqn.get(&q).cloned().unwrap_or_default() {
                    self.decl(d, true);
                }
            }
            UseKind::ClassShort(s) => {
                for d in self.short.get(&s.to_lowercase()).cloned().unwrap_or_default() {
                    self.decl(d, true);
                }
            }
            UseKind::File(t) => self.file(t),
            UseKind::Dotted(path) => {
                if let Some(first) = path.split('.').next() {
                    self.packages.insert((Lang::Py, first.to_string()));
                }
                self.dotted(&path)
            }
        }
    }

    fn member(&mut self, name: &str) {
        if !self.member_pool.insert(name.to_string()) {
            return;
        }
        for m in self.members_by_name.get(name).cloned().unwrap_or_default() {
            if let Some(p) = self.idx.decls[m].parent
                && self.live_decl[p]
            {
                self.decl(m, false);
            }
        }
        for t in self.module_files.clone() {
            if let Some(ids) = self.idx.files[t].top.get(name) {
                for &d in &ids.clone() {
                    self.decl(d, true);
                }
            }
        }
    }

    /// The classes a typed access `class::name` can reach: the class, its subclasses (which
    /// may override the member), and all their ancestors and traits (which may declare it).
    /// `None` when it isn't certain: the class isn't one project class, or nothing in the
    /// hierarchy declares the name (then `__call`/`__get` may forward it anywhere).
    pub fn typed_targets(&self, class: &str, name: &str) -> Option<Vec<usize>> {
        let targets: Vec<usize> = self
            .fqn
            .get(&class.trim_start_matches('\\').to_lowercase())
            .map(|v| v.iter().copied().filter(|&t| self.idx.decls[t].kind.is_class_like()).collect())
            .unwrap_or_default();
        let [t] = targets.as_slice() else { return None };
        let mut down = vec![*t];
        let mut seen: HashSet<usize> = HashSet::from([*t]);
        while let Some(c) = down.pop() {
            for &k in self.children.get(&c).map(Vec::as_slice).unwrap_or(&[]) {
                if seen.insert(k) {
                    down.push(k);
                }
            }
        }
        let mut up: Vec<usize> = seen.iter().copied().collect();
        while let Some(c) = up.pop() {
            for &p in self.parents.get(&c).map(Vec::as_slice).unwrap_or(&[]) {
                if seen.insert(p) {
                    up.push(p);
                }
            }
        }
        let declared = seen.iter().any(|&c| self.idx.decls[c].members.iter().any(|&m| self.idx.decls[m].name == name));
        if !declared {
            return None;
        }
        let mut out: Vec<usize> = seen.into_iter().collect();
        out.sort();
        Some(out)
    }

    fn module_import(&mut self, t: usize) {
        if !self.module_files.insert(t) {
            return;
        }
        let names: Vec<String> =
            self.idx.files[t].top.keys().filter(|n| self.member_pool.contains(*n)).cloned().collect();
        for n in names {
            for &d in &self.idx.files[t].top[&n].clone() {
                self.decl(d, true);
            }
        }
    }

    /// Mark the export `name` of file `t` (following `export *`).
    fn export(&mut self, t: usize, name: &str, seen: &mut HashSet<usize>) -> bool {
        if !seen.insert(t) {
            return false;
        }
        let file = &self.idx.files[t];
        let mut found = false;
        if name == "default" {
            for ids in file.top.values() {
                for &d in ids {
                    if self.idx.decls[d].default_export {
                        self.decl(d, true);
                        found = true;
                    }
                }
            }
        } else if let Some(ids) = file.top.get(name) {
            for &d in &ids.clone() {
                let decl = &self.idx.decls[d];
                // Python and PHP have no export keyword: any top-level name can be imported.
                if decl.exported || file.lang != Lang::Ts {
                    self.decl(d, true);
                    found = true;
                }
            }
        }
        if !found {
            for s in self.idx.files[t].star_exports.clone() {
                if self.export(s, name, seen) {
                    found = true;
                }
            }
        }
        found
    }

    fn all_exports(&mut self, t: usize, seen: &mut HashSet<usize>) {
        if !seen.insert(t) {
            return;
        }
        self.file(t);
        let lang = self.idx.files[t].lang;
        let ids: Vec<usize> = self.idx.files[t].top.values().flatten().copied().collect();
        for d in ids {
            if self.idx.decls[d].exported || lang != Lang::Ts {
                self.decl(d, true);
            }
        }
        for s in self.idx.files[t].star_exports.clone() {
            self.all_exports(s, seen);
        }
    }

    /// `"pkg.module.func"` in a Python string: the longest module prefix, then names in it.
    fn dotted(&mut self, path: &str) {
        let parts: Vec<&str> = path.split('.').collect();
        for cut in (1..=parts.len()).rev() {
            let module = parts[..cut].join(".");
            if let Some(&f) = self.idx.py_modules.get(&module) {
                self.file(f);
                if let Some(name) = parts.get(cut) {
                    if let Some(ids) = self.idx.files[f].top.get(*name) {
                        for &d in &ids.clone() {
                            self.decl(d, true);
                        }
                    }
                    for rest in &parts[cut + 1..] {
                        self.member(rest);
                    }
                }
                return;
            }
        }
    }

    /// Does this class inherit from (or implement) something outside the project?
    /// Then a framework may call any of its members, so all of them are kept.
    pub fn is_external_rooted(&mut self, d: usize) -> bool {
        if let Some(&v) = self.external_memo.get(&d) {
            return v;
        }
        self.external_memo.insert(d, false); // cycles: assume not, until shown otherwise
        let mut result = false;
        let decl = &self.idx.decls[d];
        for base in &decl.bases.clone() {
            let targets: Vec<usize> = match base {
                Base::External => {
                    result = true;
                    break;
                }
                Base::Local(n) => self.idx.files[decl.file].top.get(n).cloned().unwrap_or_default(),
                Base::Imported(f, n) => self.idx.files[*f].top.get(n).cloned().unwrap_or_default(),
                Base::Fqn(q) => self.fqn.get(&q.trim_start_matches('\\').to_lowercase()).cloned().unwrap_or_default(),
            };
            let mut classes: Vec<usize> =
                targets.into_iter().filter(|&t| self.idx.decls[t].kind.is_class_like()).collect();
            // Production code doesn't really extend a class that only exists in tests: those
            // tests stub a framework class (OpenCart's Controller, WordPress's WP_Widget), so
            // the base is the framework's, outside the project.
            if !crate::walk::is_test_path(&self.idx.files[decl.file].path) {
                classes.retain(|&t| !crate::walk::is_test_path(&self.idx.files[self.idx.decls[t].file].path));
            }
            if classes.is_empty() || classes.into_iter().any(|t| self.is_external_rooted(t)) {
                result = true;
                break;
            }
        }
        self.external_memo.insert(d, result);
        result
    }
}
