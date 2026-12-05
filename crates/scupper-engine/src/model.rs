//! The index every language fills in, and the reachability pass reads.
//!
//! A repository becomes files, declarations and uses. A *use* belongs to the
//! declaration whose body it appears in, or to the file's module scope. It only
//! counts once its owner is alive, which is what makes dead cycles dead.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Ts,
    Php,
    Py,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclKind {
    Function,
    Class,
    Interface,
    Trait,
    Enum,
    Type,
    Variable,
    Method,
    Property,
    Constant,
    EnumCase,
    /// `export { a as b } from './x'`, `export { a as b }`, `export default expr`:
    /// a name this file exports that forwards to something else.
    ReExport,
}

impl DeclKind {
    pub fn is_class_like(self) -> bool {
        matches!(self, DeclKind::Class | DeclKind::Interface | DeclKind::Trait | DeclKind::Enum)
    }
    pub fn is_member(self) -> bool {
        matches!(self, DeclKind::Method | DeclKind::Property | DeclKind::Constant | DeclKind::EnumCase)
    }
}

/// A base class, interface or trait, as written. Resolved during reachability.
#[derive(Clone, Debug)]
pub enum Base {
    /// A top-level declaration in the same file.
    Local(String),
    /// An export of another project file.
    Imported(usize, String),
    /// A PHP fully qualified name.
    Fqn(String),
    /// Something outside the project (a package, the standard library, a global).
    External,
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub file: usize,
    pub name: String,
    /// `Class.method` (TS/Python) or `App\Class::method` (PHP).
    pub qual: String,
    pub kind: DeclKind,
    pub line: usize,
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub parent: Option<usize>,
    pub exported: bool,
    pub default_export: bool,
    /// Always alive when its file (or class) is, and why: magic methods,
    /// decorators that register a function, framework conventions.
    pub keep: Option<String>,
    pub bases: Vec<Base>,
    /// PHP: the fully qualified name of a class or function.
    pub fqn: Option<String>,
    pub members: Vec<usize>,
    /// The span is shared with other declarations (`const a = 1, b = 2`,
    /// `public $a, $b;`, promoted constructor parameters): not removable alone.
    pub shared: bool,
    /// TS: the `export ` keyword's byte range, for "only used in its own file".
    pub export_kw: Option<(usize, usize)>,
    /// Class-like: how many statements its body has (Python bodies can't be empty).
    pub body_len: usize,
}

#[derive(Clone, Debug)]
pub enum ImportWhat {
    /// Named imports: `import { a, b } from`, `from m import a, b`.
    Named(Vec<String>),
    /// `import x from`: the default export.
    Default,
    /// Every export: `import * as ns`, `require()`, dynamic `import()`, `from m import *`.
    All,
    /// Module objects whose attributes are read by name: Python `import m`.
    Module,
    /// The module runs, nothing is bound: `import './side-effect'`.
    SideEffect,
}

#[derive(Clone, Debug)]
pub enum UseKind {
    /// An import of a project file (`None`: a package or something outside the project).
    Import(Option<usize>, ImportWhat),
    /// An identifier: a top-level declaration of the same file (TS/Python), or a global function (PHP).
    Name(String),
    /// A member access by name: `->x`, `::x`, `.x`, or a string naming one.
    Member(String),
    /// PHP: a member access whose receiver's class is certain (`$this->x`, `self::x`,
    /// `Foo::x`, a typed parameter). Reaches that class's hierarchy only; falls back
    /// to `Member` when the hierarchy doesn't declare the name (`__call` may forward it).
    TypedMember { class: String, name: String, line: usize },
    /// A PHP class by fully qualified name.
    Class(String),
    /// A PHP class by short name only (route strings, Blade templates).
    ClassShort(String),
    /// A file made alive directly: `require`, globs, paths in strings.
    File(usize),
    /// A Python dotted path in a string: `"app.tasks.send_mail"`.
    Dotted(String),
    /// An installed package, by import name: `lodash`, `@vue/shared`, `requests`, `rest_framework`.
    Package(String),
}

#[derive(Clone, Debug)]
pub struct Use {
    pub owner: Option<usize>,
    pub kind: UseKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryMode {
    /// The file runs: its module scope is alive.
    Load,
    /// The file runs, and a framework uses everything it declares.
    All,
    /// The file is a package's public API: everything it exports is used.
    Public,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub lang: Lang,
    pub lines: usize,
    pub uses: Vec<Use>,
    /// `export * from './x'`: names this file doesn't declare are looked up there.
    pub star_exports: Vec<usize>,
    /// Top-level declarations by name.
    pub top: HashMap<String, Vec<usize>>,
    pub parse_errors: bool,
}

#[derive(Default)]
pub struct Index {
    pub files: Vec<File>,
    pub decls: Vec<Decl>,
    pub entries: Vec<(usize, EntryMode, String)>,
    pub by_path: HashMap<String, usize>,
    /// Python module name -> file.
    pub py_modules: HashMap<String, usize>,
    pub warnings: Vec<String>,
}

impl Index {
    pub fn add_file(&mut self, path: String, lang: Lang) -> usize {
        let id = self.files.len();
        self.by_path.insert(path.clone(), id);
        self.files.push(File {
            path,
            lang,
            lines: 0,
            uses: Vec::new(),
            star_exports: Vec::new(),
            top: HashMap::new(),
            parse_errors: false,
        });
        id
    }

    pub fn add_decl(&mut self, decl: Decl) -> usize {
        let id = self.decls.len();
        if decl.parent.is_none() {
            self.files[decl.file].top.entry(decl.name.clone()).or_default().push(id);
        } else if let Some(p) = decl.parent {
            self.decls[p].members.push(id);
        }
        self.decls.push(decl);
        id
    }

    pub fn entry(&mut self, file: usize, mode: EntryMode, why: impl Into<String>) {
        self.entries.push((file, mode, why.into()));
    }
}
