//! A candidate: one piece of possibly-dead code, as the engine reported it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Display order of candidate kinds.
pub const KINDS: &[&str] = &[
    "file",
    "class",
    "function",
    "variable",
    "export",
    "type",
    "method",
    "property",
    "constant",
    "enum_member",
    "class_member",
    "dependency",
    "dev_dependency",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// `ts`, `php` or `py`.
    pub language: String,
    pub kind: String,
    /// What is unused: a file path, `file#export`, `Class::method`, a package name.
    pub symbol: String,
    /// Repository-relative path of the file that holds it (the manifest, for packages).
    pub file: String,
    pub line: Option<u64>,
    /// Which analysis found it (`scupper`).
    #[serde(default = "default_detector")]
    pub detector: String,
    /// The engine's own words, for the report.
    pub reason: String,
    /// Spans, removal kind, overrides, dependency facts.
    #[serde(default)]
    pub details: Map<String, Value>,
}

fn default_detector() -> String {
    "scupper".into()
}

impl Candidate {
    /// Stable across runs as long as the code doesn't move to another file.
    pub fn id(&self) -> String {
        let key = [self.language.as_str(), &self.kind, &self.file, &self.symbol].join("\0");
        sha1_smol::Sha1::from(key).digest().to_string()[..12].to_string()
    }

    pub fn detail_u64(&self, key: &str) -> Option<u64> {
        self.details.get(key).and_then(Value::as_u64)
    }

    pub fn detail_bool(&self, key: &str) -> bool {
        self.details.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn kind_order(&self) -> usize {
        KINDS.iter().position(|k| *k == self.kind).unwrap_or(KINDS.len())
    }

    /// The candidate as JSON, with its id.
    pub fn to_json(&self) -> Value {
        let mut v = serde_json::to_value(self).expect("candidates serialize");
        v["id"] = Value::String(self.id());
        v
    }
}
