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
mod progress;
mod remote;
mod report;
mod scan;
mod tiers;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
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
    /// Color and clickable paths: auto (only on a terminal, and not when NO_COLOR is set), always or never
    #[arg(long, global = true, value_enum, default_value = "auto")]
    color: ui::ColorChoice,
    /// Table layout: plain (aligned rows) or boxed (tables with borders)
    #[arg(long, global = true, value_enum, default_value = "plain")]
    style: ui::Layout,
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
    /// Formatted for the terminal when shown there, Markdown when written to a file or piped
    Auto,
    /// Formatted for the terminal (tables, color and links where supported)
    Text,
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
        #[arg(long, value_enum, default_value = "auto")]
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

/// The repository to work on: a local path, or the clone of a URL. Returns the directory,
/// where its paths link to, and how to name it.
fn open(path: &std::path::Path) -> Result<(PathBuf, ui::Links, String), String> {
    let given = path.to_string_lossy().to_string();
    let dir = remote::resolve(path, &home())?;
    if remote::is_remote(&given) {
        let links = ui::head(&dir).map(|c| ui::Links::web(&given, &c)).unwrap_or(ui::Links::None);
        return Ok((dir, links, given));
    }
    let root = dir.canonicalize().map_err(|_| format!("not a directory: {}", dir.display()))?;
    Ok((dir, ui::Links::Local { root }, given))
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

fn emit(r: &ScanResult, show: &Show, st: &ui::Style, links: &ui::Links, source: &str) {
    if show.json {
        let mut v = r.to_json();
        let keep: Vec<String> = filtered(r, show).iter().map(|c| c.id()).collect();
        if let Some(cands) = v.get_mut("candidates").and_then(Value::as_array_mut) {
            cands.retain(|c| c["id"].as_str().is_some_and(|id| keep.iter().any(|k| k == id)));
        }
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        return;
    }
    let shown = filtered(r, show);
    let narrowed = !show.kind.is_empty() || !show.tier.is_empty();
    print!("{}", ui::scan(r, &shown, show.limit, narrowed, false, st, links, source));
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
    let st = ui::Style::detect(cli.color, cli.style);
    // The banner first, before any progress, for output a person reads (not JSON or Markdown).
    let human = match &cli.command {
        Command::Scan { show, .. } | Command::Replay { show, .. } => !show.json,
        Command::Report { format, out, .. } => {
            matches!(format, Format::Text) || (matches!(format, Format::Auto) && out.is_none())
        }
        Command::Fix { json, .. } => !json,
        _ => false,
    };
    if st.color && human {
        use std::io::Write;
        println!("{}", st.banner(ui::DOCS));
        let _ = std::io::stdout().flush();
    }
    match cli.command {
        Command::Scan { path, show } => {
            let (dir, links, source) = open(&path)?;
            let r = scan::scan(&dir, &journal)?;
            emit(&r, &show, &st, &links, &source);
        }
        Command::Replay { run_id, show } => {
            let r = scan::replay(&journal, &run_id)?;
            let links = ui::Links::Local { root: PathBuf::from(&r.root) };
            let source = r.root.clone();
            emit(&r, &show, &st, &links, &source);
        }
        Command::Report { path, run, format, out } => {
            let (r, links, source) = match run {
                Some(id) => {
                    let r = scan::replay(&journal, &id)?;
                    let root = PathBuf::from(&r.root);
                    let source = r.root.clone();
                    (r, ui::Links::Local { root }, source)
                }
                None => {
                    let (dir, links, source) = open(&path)?;
                    (scan::scan(&dir, &journal)?, links, source)
                }
            };
            // In a terminal, a formatted report; to a file or a pipe, Markdown (or JSON for a .json file).
            let format = match format {
                Format::Auto => match &out {
                    Some(p) if p.extension().is_some_and(|e| e == "json") => Format::Json,
                    Some(_) => Format::Md,
                    None if std::io::IsTerminal::is_terminal(&std::io::stdout()) => Format::Text,
                    None => Format::Md,
                },
                f => f,
            };
            if let (Format::Text, None) = (&format, &out) {
                let all: Vec<&candidate::Candidate> = r.candidates.iter().collect();
                print!("{}", ui::scan(&r, &all, usize::MAX, false, true, &st, &links, &source));
                return Ok(ExitCode::SUCCESS);
            }
            // Markdown links only to the web: a local path means nothing to the report's readers.
            let md_links = if matches!(links, ui::Links::Web { .. }) { links } else { ui::Links::None };
            let text = match format {
                Format::Json => serde_json::to_string_pretty(&r.to_json()).unwrap(),
                Format::Text => {
                    let all: Vec<&candidate::Candidate> = r.candidates.iter().collect();
                    let plain = ui::Style { color: false, ..st };
                    ui::scan(&r, &all, usize::MAX, false, true, &plain, &ui::Links::None, &source)
                }
                Format::Md | Format::Auto => report::render(&r, &generated(), &md_links),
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
            let (dir, _, _) = open(&path)?;
            let r = fix::fix(&dir, &journal, &home(), opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r.to_json()).unwrap());
            } else {
                render_fix(&r);
            }
        }
        Command::Engine { command } => {
            let v = match command {
                EngineCommand::Analyse { path } => {
                    let (path, _, _) = open(&path)?;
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
    // The logo above --help and --version, on a color terminal; piped output stays plain.
    let st = ui::Style::detect(ui::ColorChoice::Auto, ui::Layout::Plain);
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 2 && matches!(args[1].as_str(), "-V" | "--version") {
        if st.color {
            print!("{}", st.banner(ui::DOCS));
        } else {
            println!("scupper {}", env!("CARGO_PKG_VERSION"));
        }
        return ExitCode::SUCCESS;
    }
    let mut cmd = Cli::command();
    if st.color {
        cmd = cmd.before_help(st.banner(ui::DOCS));
    }
    let cli = match Cli::from_arg_matches(&cmd.get_matches()) {
        Ok(c) => c,
        Err(e) => e.exit(),
    };
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            progress::clear();
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
