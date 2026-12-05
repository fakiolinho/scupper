//! `scupper.toml`: optional per-repository settings. Everything has a default.

use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Code changed more recently than this is never tier A: it may not be wired up yet.
    pub min_age_days: i64,
    /// Glob patterns matched against a candidate's symbol or file: never removed.
    pub keep: Vec<String>,
    /// A comment with this text right above a declaration keeps it.
    pub keep_marker: String,
}

impl Default for Config {
    fn default() -> Self {
        Config { min_age_days: 30, keep: Vec::new(), keep_marker: "@scupper-keep".into() }
    }
}

#[derive(Deserialize, Default)]
struct File {
    #[serde(default)]
    scan: Scan,
    #[serde(default)]
    keep: Keep,
}

#[derive(Deserialize, Default)]
struct Scan {
    min_age_days: Option<i64>,
}

#[derive(Deserialize, Default)]
struct Keep {
    #[serde(default)]
    symbols: Vec<String>,
    marker: Option<String>,
}

impl Config {
    pub fn load(root: &Path) -> Result<Config, String> {
        let path = root.join("scupper.toml");
        let Ok(text) = std::fs::read_to_string(&path) else { return Ok(Config::default()) };
        let file: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let min_age_days = file.scan.min_age_days.unwrap_or(30);
        if min_age_days < 0 {
            return Err(format!("{}: scan.min_age_days can't be negative", path.display()));
        }
        Ok(Config {
            min_age_days,
            keep: file.keep.symbols,
            keep_marker: file.keep.marker.unwrap_or_else(|| "@scupper-keep".into()),
        })
    }

    /// The keep pattern that matches this symbol or file, if any.
    pub fn kept_by(&self, symbol: &str, file: &str) -> Option<&str> {
        self.keep.iter().map(String::as_str).find(|p| glob(p, symbol) || glob(p, file))
    }
}

/// Shell-style globs as in Python's `fnmatchcase`: `*` matches anything (slashes included), `?` one character.
pub fn glob(pattern: &str, text: &str) -> bool {
    let mut re = String::from("^");
    for c in pattern.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).is_ok_and(|r| r.is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), Config::default());
        std::fs::write(
            dir.path().join("scupper.toml"),
            "[scan]\nmin_age_days = 7\n[keep]\nsymbols = [\"App\\\\Legacy\\\\*\", \"src/sdk/**\"]\n",
        )
        .unwrap();
        let c = Config::load(dir.path()).unwrap();
        assert_eq!(c.min_age_days, 7);
        assert_eq!(c.kept_by("App\\Legacy\\Old::x", "app/Legacy/Old.php"), Some("App\\Legacy\\*"));
        assert_eq!(c.kept_by("src/sdk/index.ts#x", "src/sdk/index.ts"), Some("src/sdk/**"));
        assert_eq!(c.kept_by("App\\New::x", "app/New.php"), None);
        std::fs::write(dir.path().join("scupper.toml"), "[scan\n").unwrap();
        assert!(Config::load(dir.path()).is_err());
        std::fs::write(dir.path().join("scupper.toml"), "[scan]\nmin_age_days = -1\n").unwrap();
        assert!(Config::load(dir.path()).is_err());
    }
}
