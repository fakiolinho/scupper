//! scupper: finds dead code in TypeScript/JavaScript, PHP and Python, and removes it with proof.
//!
//!     scupper scan [PATH]          dead-code candidates and how sure we are (tiers A/B/C)
//!     scupper report [PATH]        the same, as a Markdown (or JSON) report for review
//!     scupper replay RUN_ID        re-show a recorded scan offline (nothing runs)
//!     scupper fix [PATH]           remove tier A dead code in verified change sets (patches; --pr, --branches)
//!     scupper engine analyse PATH  the engine's raw JSON
//!     scupper doctor               check what Scupper needs

mod candidate;
mod config;
mod evidence;
mod fix;
mod journal;
mod remote;
mod report;
mod scan;
mod tiers;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use serde_json::Value;

use crate::candidate::KINDS;
use crate::scan::ScanResult;
use crate::tiers::TIERS;

#[derive(Parser)]
#[command(name = "scupper", version, about = "Find dead code, and remove it with proof.")]
struct Cli {
    /// Jackline journal (default: ~/.scupper/journal.db; SCUPPER_HOME moves it)
    #[arg(long, global = true)]
    journal: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args, Clone)]
struct Show {
    /// Machine-readable output
    #[arg(long)]
    json: bool,
    /// Candidates to list (0 = counts only)
    #[arg(long, default_value_t = 25)]
    limit: usize,
    /// Only this kind (repeatable)
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(KINDS))]
    kind: Vec<String>,
    /// Only this tier (repeatable)
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(TIERS))]
    tier: Vec<String>,
}

#[derive(Clone, ValueEnum)]
enum Format {
    Md,
    Json,
}

#[derive(Subcommand)]
enum Command {
    /// Find dead-code candidates in a repository
    Scan {
        /// A local repository, or a git URL (https://, git@..., ssh://), cloned under ~/.scupper/remotes
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        show: Show,
    },
    /// A Markdown or JSON report of a scan
    Report {
        /// A local repository, or a git URL (https://, git@..., ssh://), cloned under ~/.scupper/remotes
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Report on a recorded scan instead of scanning again
        #[arg(long)]
        run: Option<String>,
        #[arg(long, value_enum, default_value = "md")]
        format: Format,
        /// Write to this file instead of stdout
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Re-show a recorded scan offline: nothing runs, every step's recorded result is reused
    Replay {
        run_id: String,
        #[command(flatten)]
        show: Show,
    },
    /// Remove tier A dead code: one deletion-only, verified change set at a time (in private clones)
    Fix {
        /// A local repository, or a git URL (https://, git@..., ssh://), cloned under ~/.scupper/remotes
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Skip the Docker verification (edits are still deletion-only and re-checked by the engine)
        #[arg(long)]
        no_verify: bool,
        /// Push each verified change set to a local `scupper/<set>` branch of the repository
        #[arg(long)]
        branches: bool,
        /// Open a pull request for each verified change set (pushes `scupper/<set>` to the `origin` remote; needs `gh`)
        #[arg(long, conflicts_with = "no_verify")]
        pr: bool,
        /// Let the CI fixer (Claude) try to repair change sets that fail verification, by restoring
        /// removed items or deleting lines that use removed code; it can't add code. Needs ANTHROPIC_API_KEY.
        #[arg(long, conflicts_with = "no_verify")]
        fixer: bool,
        /// The fixer's model
        #[arg(long, default_value = fix::fixer::DEFAULT_MODEL)]
        fixer_model: String,
        /// Most the fixer may spend on one change set, in USD
        #[arg(long, default_value_t = 0.5)]
        fixer_budget: f64,
        /// Most the fixer may spend in the whole run, in USD
        #[arg(long, default_value_t = 5.0)]
        fixer_max: f64,
        /// Only these change sets (repeatable; names from a previous run)
        #[arg(long)]
        only: Vec<String>,
        /// Most files per change set
        #[arg(long, default_value_t = fix::plan::MAX_FILES)]
        max_files: usize,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// The analysis engine on its own (JSON)
    Engine {
        #[command(subcommand)]
        command: EngineCommand,
    },
    /// Check what Scupper needs
    Doctor,
}

#[derive(Subcommand)]
enum EngineCommand {
    /// Candidates, statistics and warnings for a repository
    Analyse { path: PathBuf },
    /// Import statements none of whose names a file uses
    UnusedImports { path: PathBuf, files: Vec<String> },
}

fn home() -> PathBuf {
    std::env::var_os("SCUPPER_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".scupper"))
}

fn generated() -> String {
    let id = scan::new_run_id("x");
    let p: Vec<&str> = id.split('-').collect();
    format!("{}-{}-{} {}:{} UTC", &p[1][..4], &p[1][4..6], &p[1][6..8], &p[2][..2], &p[2][2..4])
}

fn filtered<'a>(r: &'a ScanResult, show: &Show) -> Vec<&'a candidate::Candidate> {
    r.candidates
        .iter()
        .filter(|c| {
            (show.kind.is_empty() || show.kind.contains(&c.kind))
                && (show.tier.is_empty() || show.tier.iter().any(|t| t == r.tier(c)))
        })
        .collect()
}

fn emit(r: &ScanResult, show: &Show) {
    if show.json {
        let mut v = r.to_json();
        let keep: Vec<String> = filtered(r, show).iter().map(|c| c.id()).collect();
        if let Some(cands) = v.get_mut("candidates").and_then(Value::as_array_mut) {
            cands.retain(|c| c["id"].as_str().is_some_and(|id| keep.iter().any(|k| k == id)));
        }
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        return;
    }
    println!("Scanned {}", r.root);
    println!("  stack: {}", report::stack_line(r));
    println!("  run:   {}  ({:.1}s; replay with `scupper replay {}`)", r.run_id, r.seconds, r.run_id);
    for w in &r.warnings {
        println!("  ⚠ {w}");
    }
    for e in &r.errors {
        println!("  ✖ {e}");
    }
    let shown = filtered(r, show);
    let narrowed = !show.kind.is_empty() || !show.tier.is_empty();
    let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
    for c in &shown {
        *counts.entry((c.kind.as_str(), r.tier(c))).or_default() += 1;
    }
    println!();
    println!(
        "{} candidates{}",
        shown.len(),
        if narrowed { format!(" (of {})", r.candidates.len()) } else { String::new() }
    );
    println!("  {:<15} {}", "", TIERS.iter().map(|t| format!("{t:>5}")).collect::<Vec<_>>().join(" "));
    for k in KINDS {
        if TIERS.iter().any(|t| counts.contains_key(&(*k, *t))) {
            println!(
                "  {k:<15} {}",
                TIERS
                    .iter()
                    .map(|t| format!("{:>5}", counts.get(&(*k, *t)).unwrap_or(&0)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
    println!(
        "  {:<15} {}",
        "all",
        TIERS
            .iter()
            .map(|t| format!("{:>5}", counts.iter().filter(|((_, tt), _)| tt == t).map(|(_, n)| n).sum::<usize>()))
            .collect::<Vec<_>>()
            .join(" ")
    );
    println!("  A = no references found, B = one question first, C = keep");
    if shown.is_empty() || show.limit == 0 {
        return;
    }
    println!();
    for c in shown.iter().take(show.limit) {
        println!("  {}  {}  {:<14} {}", r.tier(c), c.id(), c.kind, c.symbol);
        if c.kind != "file" {
            let at = c.line.map(|l| format!("{}:{l}", c.file)).unwrap_or_else(|| c.file.clone());
            println!("     {:12}  {:<14} at {at}", "", "");
        }
        if let Some(first) = r.assessments.get(&c.id()).and_then(|a| a.reasons.first()) {
            println!("     {:12}  {:<14} {first}", "", "");
        }
    }
    if shown.len() > show.limit {
        println!(
            "  … {} more (use --limit 0 for counts only, --json or `scupper report` for all)",
            shown.len() - show.limit
        );
    }
}

fn render_fix(r: &fix::FixResult) {
    println!(
        "Fixed {} at {} (scan {}, run {}, {:.0}s)",
        r.origin.display(),
        &r.head[..r.head.len().min(10)],
        r.scan.run_id,
        r.run_id,
        r.seconds
    );
    println!("  work: {}", r.workdir.display());
    if r.sets.is_empty() {
        println!("\nNo tier A candidates to remove.");
    }
    for s in &r.sets {
        let name = s["name"].as_str().unwrap_or("");
        let status = s["status"].as_str().unwrap_or("");
        let mark = if status.starts_with("verified") {
            "✔"
        } else if status.starts_with("failed") {
            "✖"
        } else {
            "•"
        };
        let removed = s.pointer("/edit/edit/removed").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
        let stat = s.pointer("/edit/shortstat").and_then(Value::as_str).unwrap_or("");
        println!("\n  {mark} {name}: {status}");
        println!("      {removed} removed; {stat}");
        if let Some(p) = s.pointer("/edit/patch").and_then(Value::as_str) {
            println!("      patch: {p}");
        }
        if let Some(b) = s.pointer("/branch/branch").and_then(Value::as_str) {
            println!("      branch: {b}");
        }
        if let Some(f) = s.get("fixer") {
            println!(
                "      fixer: {} (${:.2}{})",
                f["summary"].as_str().unwrap_or(""),
                f["usd"].as_f64().unwrap_or(0.0),
                if f.get("rejected").is_some() { "; its result was rejected" } else { "" }
            );
        }
        if let Some(u) = s.pointer("/pull_request/url").and_then(Value::as_str) {
            println!("      pull request: {u}");
        } else if let Some(b) = s.get("pr_body").and_then(Value::as_str) {
            println!("      pull request description: {b}");
        }
    }
    if !r.skipped.is_empty() {
        println!("\n  {} tier A candidate(s) not removed automatically:", r.skipped.len());
        for s in r.skipped.iter().take(10) {
            println!(
                "    - {} {}: {}",
                s["kind"].as_str().unwrap_or(""),
                s["symbol"].as_str().unwrap_or(""),
                s["why"].as_str().unwrap_or("")
            );
        }
    }
}

fn which(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    let text = String::from_utf8_lossy(if out.stdout.is_empty() { &out.stderr } else { &out.stdout }).to_string();
    out.status.success().then(|| text.lines().next().unwrap_or("").trim().to_string())
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let journal = cli.journal.clone().unwrap_or_else(|| home().join("journal.db"));
    let needs_journal = matches!(cli.command, Command::Replay { .. } | Command::Report { run: Some(_), .. });
    if needs_journal && !journal.is_file() {
        return Err(format!("no journal at {}", journal.display()));
    }
    match cli.command {
        Command::Scan { path, show } => {
            let r = scan::scan(&remote::resolve(&path, &home())?, &journal)?;
            emit(&r, &show);
        }
        Command::Replay { run_id, show } => {
            let r = scan::replay(&journal, &run_id)?;
            emit(&r, &show);
        }
        Command::Report { path, run, format, out } => {
            let r = match run {
                Some(id) => scan::replay(&journal, &id)?,
                None => scan::scan(&remote::resolve(&path, &home())?, &journal)?,
            };
            let text = match format {
                Format::Json => serde_json::to_string_pretty(&r.to_json()).unwrap(),
                Format::Md => report::render(&r, &generated()),
            };
            match out {
                Some(p) => {
                    std::fs::write(&p, text + "\n").map_err(|e| format!("can't write {}: {e}", p.display()))?;
                    let n: Vec<usize> = TIERS.iter().map(|t| r.in_tier(t).len()).collect();
                    println!(
                        "Wrote {}: {} tier A, {} tier B, {} tier C (scan {})",
                        p.display(),
                        n[0],
                        n[1],
                        n[2],
                        r.run_id
                    );
                }
                None => println!("{text}"),
            }
        }
        Command::Fix {
            path,
            no_verify,
            branches,
            pr,
            fixer,
            fixer_model,
            fixer_budget,
            fixer_max,
            only,
            max_files,
            json,
        } => {
            let fixer = fixer.then_some(fix::FixerOptions {
                model: fixer_model,
                max_usd_set: fixer_budget,
                max_usd_run: fixer_max,
            });
            if fixer.is_some() {
                fix::fixer::Anthropic::from_env()?;
            }
            let opts = fix::Options { verify: !no_verify, branches, pr, only, max_files, fixer };
            let r = fix::fix(&remote::resolve(&path, &home())?, &journal, &home(), opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r.to_json()).unwrap());
            } else {
                render_fix(&r);
            }
        }
        Command::Engine { command } => {
            let v = match command {
                EngineCommand::Analyse { path } => {
                    let path = remote::resolve(&path, &home())?;
                    let root = path.canonicalize().map_err(|_| format!("not a directory: {}", path.display()))?;
                    scupper_engine::analyse(&root, &["ts", "php", "py"])
                }
                EngineCommand::UnusedImports { path, files } => {
                    let root = path.canonicalize().map_err(|_| format!("not a directory: {}", path.display()))?;
                    scupper_engine::unused_imports(&root, &files)
                }
            };
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
        }
        Command::Doctor => {
            let checks = [
                ("git", which("git", &["--version"])),
                (
                    "docker",
                    which("docker", &["info", "--format", "{{.ServerVersion}}"]).map(|v| format!("running ({v})")),
                ),
            ];
            println!("  ✔ scupper   {}", env!("CARGO_PKG_VERSION"));
            for (name, v) in checks {
                println!(
                    "  {} {:<9} {}",
                    if v.is_some() { "✔" } else { "✖" },
                    name,
                    v.unwrap_or_else(|| "missing".into())
                );
            }
            println!("  journal   {}", journal.display());
            println!("\ngit gives candidates their age (needed for tier A); Docker verifies removals (`scupper fix`).");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
