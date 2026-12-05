//! Repositories given by URL instead of a local path.
//!
//! Scupper keeps its own clone under `~/.scupper/remotes/<host>/<path>`, brought
//! up to date with the remote's default branch on every run, so your own
//! checkouts are never involved. Private repositories use your existing git
//! credentials (SSH keys, the GitHub CLI's credential helper); git never
//! prompts, so a missing credential fails with a message instead of hanging.
//!
//! PHP projects get their Composer packages installed in that clone (in
//! Docker): without `vendor/`, members a framework calls by name could look
//! unused.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn is_remote(s: &str) -> bool {
    ["https://", "http://", "ssh://", "git@", "file://"].iter().any(|p| s.starts_with(p))
}

/// `https://github.com/owner/repo.git` -> `github.com/owner/repo`.
fn key(url: &str) -> Result<PathBuf, String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let rest = rest.strip_prefix("git@").unwrap_or(rest).replacen(':', "/", 1);
    let rest = rest.rsplit_once('@').map(|(_, r)| r.to_string()).unwrap_or(rest);
    let mut path = PathBuf::new();
    for part in rest.trim_end_matches('/').trim_end_matches(".git").split('/') {
        let clean: String =
            part.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
        if !clean.is_empty() && clean != "." && clean != ".." {
            path.push(clean);
        }
    }
    if path.as_os_str().is_empty() {
        return Err(format!("can't make sense of the repository URL {url}"));
    }
    Ok(path)
}

fn git(cwd: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).env("GIT_TERMINAL_PROMPT", "0").env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = cmd.output().map_err(|e| format!("git isn't available: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Clone (or refresh) the repository at `url` and return the local clone, on the default branch.
pub fn checkout(url: &str, home: &Path) -> Result<PathBuf, String> {
    let dir = home.join("remotes").join(key(url)?);
    let hint =
        "check the URL, and that git can reach it without a prompt (an SSH key, or `gh auth setup-git` for HTTPS)";
    if dir.join(".git").is_dir() {
        crate::progress::start(format!("Updating {}", dir.display()));
        git(Some(&dir), &["remote", "set-url", "origin", url])?;
        git(Some(&dir), &["fetch", "--quiet", "--prune", "origin"])
            .map_err(|e| format!("couldn't fetch {url}: {e}\n{hint}"))?;
        // Follow the remote's default branch, even if it changed.
        let _ = git(Some(&dir), &["remote", "set-head", "origin", "--auto"]);
        let head = git(Some(&dir), &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])?;
        let branch = head.strip_prefix("origin/").unwrap_or(&head).to_string();
        git(Some(&dir), &["checkout", "--quiet", "--force", "-B", &branch, &head])?;
        git(Some(&dir), &["clean", "--quiet", "-fd"])?; // untracked files; ignored ones (vendor/) stay
    } else {
        crate::progress::start(format!("Cloning {url}"));
        std::fs::create_dir_all(dir.parent().unwrap()).map_err(|e| e.to_string())?;
        git(None, &["clone", "--quiet", url, &dir.to_string_lossy()])
            .map_err(|e| format!("couldn't clone {url}: {e}\n{hint}"))?;
    }
    crate::progress::finish();
    install_vendor(&dir);
    Ok(dir)
}

/// `composer install` in Docker, for PHP projects with a lockfile. A failure is a warning:
/// the scan still runs, with less evidence.
fn install_vendor(dir: &Path) {
    if !dir.join("composer.lock").is_file() {
        return;
    }
    crate::progress::start("Installing Composer packages (Docker) so they count as evidence");
    let out = Command::new("docker")
        .args(["run", "--rm", "-v", &format!("{}:/app", dir.display()), "-w", "/app"])
        .args(["-v", "scupper-cache-composer:/tmp/composer-cache", "-e", "COMPOSER_CACHE_DIR=/tmp/composer-cache"])
        .args([
            "composer:2",
            "composer",
            "install",
            "--no-interaction",
            "--no-progress",
            "--ignore-platform-reqs",
            "--no-scripts",
            "--quiet",
        ])
        .output();
    crate::progress::finish();
    match out {
        Ok(o) if o.status.success() => {}
        Ok(o) => eprintln!(
            "warning: composer install failed, so packages in vendor/ won't count as evidence: {}",
            String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").trim()
        ),
        Err(e) => eprintln!("warning: Docker isn't available ({e}), so packages in vendor/ won't count as evidence"),
    }
}

/// A local path as given, or the clone of a URL.
pub fn resolve(path: &Path, home: &Path) -> Result<PathBuf, String> {
    let s = path.to_string_lossy();
    if is_remote(&s) { checkout(&s, home) } else { Ok(path.to_path_buf()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_become_tidy_paths() {
        for (url, want) in [
            ("https://github.com/acme/shop-api", "github.com/acme/shop-api"),
            ("https://github.com/acme/shop-api.git/", "github.com/acme/shop-api"),
            ("git@github.com:acme/shop-api.git", "github.com/acme/shop-api"),
            ("ssh://git@gitlab.example.com/team/sub/app.git", "gitlab.example.com/team/sub/app"),
            ("https://user@host.test/../../etc", "host.test/etc"),
        ] {
            assert_eq!(key(url).unwrap(), PathBuf::from(want), "{url}");
        }
        assert!(is_remote("git@github.com:a/b") && !is_remote("./src") && !is_remote("/tmp/x"));
    }

    #[test]
    fn clones_then_follows_the_default_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let run = |dir: &Path, args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@x")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@x")
                .output()
                .unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        std::fs::create_dir_all(&src).unwrap();
        run(&src, &["init", "-q", "-b", "trunk"]);
        std::fs::write(src.join("a.txt"), "one\n").unwrap();
        run(&src, &["add", "-A"]);
        run(&src, &["commit", "-qm", "one"]);
        let url = format!("file://{}", src.display());
        let home = tmp.path().join("home");

        let dir = checkout(&url, &home).unwrap();
        assert!(dir.starts_with(home.join("remotes")));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");

        // A new commit upstream, and a stray file in the clone: the next run has the commit, not the file.
        std::fs::write(src.join("a.txt"), "two\n").unwrap();
        run(&src, &["commit", "-qam", "two"]);
        std::fs::write(dir.join("stray.txt"), "x").unwrap();
        let again = checkout(&url, &home).unwrap();
        assert_eq!(again, dir);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two\n");
        assert!(!dir.join("stray.txt").exists());
        assert_eq!(git(Some(&dir), &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap(), "trunk");

        assert!(checkout("file:///nonexistent/repo", &home).unwrap_err().contains("couldn't clone"));
    }
}
