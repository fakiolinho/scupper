//! The `scupper` binary end to end, on the golden fixtures.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/engine").join(name)
}

fn scupper(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scupper")).args(args).env("SCUPPER_HOME", home).output().unwrap()
}

fn json(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A copy of a fixture as its own git repository, committed long ago (so tier A is possible).
fn repo(name: &str, dir: &Path) -> PathBuf {
    let dest = dir.join(name);
    copy(&fixture(name), &dest);
    for args in [vec!["init", "-q"], vec!["add", "-A"], vec!["commit", "-qm", "init"]] {
        let ok = Command::new("git")
            .args(&args)
            .current_dir(&dest)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .env("GIT_AUTHOR_DATE", "2024-01-01T00:00:00")
            .env("GIT_COMMITTER_DATE", "2024-01-01T00:00:00")
            .status()
            .unwrap();
        assert!(ok.success());
    }
    dest
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

#[test]
fn scan_is_journaled_and_replays_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = repo("py", tmp.path());
    let live = json(&scupper(&home, &["scan", root.to_str().unwrap(), "--json"]));
    let symbols: Vec<&str> =
        live["candidates"].as_array().unwrap().iter().map(|c| c["symbol"].as_str().unwrap()).collect();
    assert!(symbols.contains(&"src/shop/orphan.py") && symbols.contains(&"requests"));
    assert!(live["tiers"]["A"].as_u64().unwrap() > 0, "old, unreferenced code is tier A");
    // Replay: nothing runs, the same result comes back from the journal.
    std::fs::remove_dir_all(&root).unwrap();
    let again = json(&scupper(&home, &["replay", live["run_id"].as_str().unwrap(), "--json"]));
    assert_eq!(again["candidates"], live["candidates"]);
    assert_eq!(again["tiers"], live["tiers"]);
}

#[test]
fn report_writes_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = repo("php", tmp.path());
    let out_file = tmp.path().join("report.md");
    let out = scupper(&home, &["report", root.to_str().unwrap(), "--out", out_file.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let md = std::fs::read_to_string(&out_file).unwrap();
    assert!(md.starts_with("# Dead code report: php"));
    assert!(md.contains("## Tier A") && md.contains("`LegacyController.php`") || md.contains("LegacyController"));
}

#[test]
fn errors_are_short_and_exit_2() {
    let tmp = tempfile::tempdir().unwrap();
    let out = scupper(tmp.path(), &["replay", "scan-nope"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: no journal"));
    let out = scupper(tmp.path(), &["scan", tmp.path().join("missing").to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn fix_removes_tier_a_in_private_clones_and_writes_patches() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = repo("py", tmp.path());
    let before = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&root).output().unwrap().stdout;
    let r = json(&scupper(&home, &["fix", root.to_str().unwrap(), "--no-verify", "--json"]));
    let sets = r["sets"].as_array().unwrap();
    assert!(!sets.is_empty());
    for s in sets {
        assert_eq!(s["status"], "edited", "{s}");
        assert_eq!(s["recheck"]["ok"], true);
        let patch = std::fs::read_to_string(s["edit"]["patch"].as_str().unwrap()).unwrap();
        assert!(patch.contains("-def never_sent():") || patch.contains("orphan.py"));
        assert!(!patch.lines().any(|l| l.starts_with('+') && !l.starts_with("+++")), "deletion-only:\n{patch}");
    }
    // The repository itself is untouched: same HEAD, no new branches, files still there.
    let after = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&root).output().unwrap().stdout;
    assert_eq!(before, after);
    assert!(root.join("src/shop/orphan.py").exists());
    let branches =
        Command::new("git").args(["branch", "--list", "scupper/*"]).current_dir(&root).output().unwrap().stdout;
    assert!(branches.is_empty());
}

#[test]
fn fix_never_commits_the_linked_dependency_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = repo("ts", tmp.path());
    // Installed dependencies, ignored the usual way (`dir/` matches directories, not links).
    std::fs::create_dir_all(root.join("node_modules/left-pad")).unwrap();
    std::fs::write(root.join("node_modules/left-pad/index.js"), "module.exports = 1;\n").unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    let r = json(&scupper(&home, &["fix", root.to_str().unwrap(), "--no-verify", "--json"]));
    let sets = r["sets"].as_array().unwrap();
    assert!(!sets.is_empty());
    for s in sets {
        assert_eq!(s["status"], "edited", "{s}");
        let patch = std::fs::read_to_string(s["edit"]["patch"].as_str().unwrap()).unwrap();
        assert!(!patch.contains("node_modules"), "{patch}");
    }
}

#[test]
fn typed_calls_to_other_classes_dont_count_as_text_references() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = repo("php", tmp.path());
    let r = json(&scupper(&home, &["scan", root.to_str().unwrap(), "--json"]));
    let archive = r["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["symbol"] == "App\\Reports\\Mailer::archive")
        .expect("Mailer::archive is a candidate");
    // `$this->archive()` in Reports.php matches the text search, but the engine knows it's Reports::archive.
    let explained = archive["details"]["explained_refs"].as_array().unwrap();
    assert!(explained.iter().any(|e| e.as_str().unwrap().starts_with("app/Reports/Reports.php:")), "{archive}");
    assert_eq!(archive["evidence"]["text_ref_count"], 0, "{archive}");
    assert_eq!(archive["tier"], "A", "{archive}");
}
