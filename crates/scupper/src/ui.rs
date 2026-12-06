//! Terminal output: the banner, what to do next, and the candidates.
//!
//! Like pq-doctor: color and the gradient wordmark only on a terminal (never
//! with NO_COLOR or `--color never`), `--style plain` (aligned rows) or
//! `--style boxed` (rounded borders). Paths are clickable (OSC 8 hyperlinks):
//! to the local file for a local repository, to the file on its host (pinned
//! to the scanned commit, at the line) for a repository given by URL.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use crate::candidate::{Candidate, KINDS};
use crate::scan::ScanResult;
use crate::tiers::TIERS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Layout {
    /// Aligned rows, no borders (the default).
    Plain,
    /// Tables with rounded borders.
    Boxed,
}

/// Where a path should take you when clicked.
#[derive(Debug, Clone)]
pub enum Links {
    None,
    /// A local checkout: open the file (in the editor, when the terminal is an editor's).
    Local {
        root: PathBuf,
    },
    /// A repository given by URL: the file on its host, at the scanned commit.
    Web {
        base: String,
        commit: String,
    },
}

impl Links {
    /// `https://github.com/acme/app` (any URL form) -> links at `commit`.
    pub fn web(url: &str, commit: &str) -> Links {
        let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
        let rest = rest.strip_prefix("git@").unwrap_or(rest).replacen(':', "/", 1);
        let rest = rest.rsplit_once('@').map(|(_, r)| r.to_string()).unwrap_or(rest);
        let base = format!("https://{}", rest.trim_end_matches('/').trim_end_matches(".git"));
        Links::Web { base, commit: commit.to_string() }
    }

    pub fn target(&self, file: &str, line: Option<u64>) -> Option<String> {
        match self {
            Links::None => None,
            Links::Local { root } => {
                let abs = root.join(file);
                let path = abs.to_string_lossy();
                let line = line.unwrap_or(1);
                if let Ok(t) = std::env::var("SCUPPER_LINK") {
                    return Some(t.replace("{path}", &path).replace("{line}", &line.to_string()));
                }
                // In an editor's terminal, open the editor at the line; elsewhere, the file.
                let editor = std::env::var("TERM_PROGRAM").ok();
                let bundle = std::env::var("__CFBundleIdentifier").unwrap_or_default().to_lowercase();
                match editor.as_deref() {
                    Some("vscode") if bundle.contains("cursor") => Some(format!("cursor://file{path}:{line}")),
                    Some("vscode") => Some(format!("vscode://file{path}:{line}")),
                    _ => Some(format!("file://{path}")),
                }
            }
            Links::Web { base, commit } => {
                let anchor = |prefix: &str| line.map(|l| format!("{prefix}{l}")).unwrap_or_default();
                Some(if base.contains("gitlab") {
                    format!("{base}/-/blob/{commit}/{file}{}", anchor("#L"))
                } else if base.contains("bitbucket") {
                    format!("{base}/src/{commit}/{file}{}", anchor("#lines-"))
                } else {
                    format!("{base}/blob/{commit}/{file}{}", anchor("#L"))
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub color: bool,
    pub truecolor: bool,
    pub width: usize,
    pub layout: Layout,
}

impl Style {
    pub fn detect(choice: ColorChoice, layout: Layout) -> Style {
        let tty = std::io::stdout().is_terminal();
        let color = match choice {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                tty && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                    && std::env::var("TERM").map_or(true, |t| t != "dumb")
            }
        };
        let width = terminal_size::terminal_size()
            .map(|(w, _)| w.0 as usize)
            .or_else(|| std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()))
            .unwrap_or(100)
            .clamp(60, 160);
        let truecolor = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
            || std::env::var("TERM_PROGRAM")
                .is_ok_and(|v| matches!(v.as_str(), "iTerm.app" | "WezTerm" | "vscode" | "ghostty" | "WarpTerminal"));
        Style { color, truecolor, width, layout }
    }

    #[cfg(test)]
    pub fn plain(width: usize) -> Style {
        Style { color: false, truecolor: false, width, layout: Layout::Plain }
    }

    fn paint(&self, s: &str, code: &str) -> String {
        if self.color && !s.is_empty() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    pub fn bold(&self, s: &str) -> String {
        self.paint(s, "1")
    }
    pub fn dim(&self, s: &str) -> String {
        self.paint(s, "2")
    }
    pub fn green(&self, s: &str) -> String {
        self.paint(s, "1;32")
    }
    pub fn yellow(&self, s: &str) -> String {
        self.paint(s, "1;33")
    }
    pub fn red(&self, s: &str) -> String {
        self.paint(s, "1;31")
    }
    pub fn code(&self, s: &str) -> String {
        self.paint(s, "36")
    }

    /// `text` as a clickable link (OSC 8), on a color terminal.
    pub fn link(&self, text: &str, target: Option<&str>) -> String {
        match target {
            Some(t) if self.color => format!("\x1b]8;;{t}\x1b\\{text}\x1b]8;;\x1b\\"),
            _ => text.to_string(),
        }
    }

    /// Text in the brand gradient (sea blue to signal orange) at `t` (0 to 1).
    fn gradient(&self, text: &str, t: f32) -> String {
        if !self.color {
            return text.to_string();
        }
        let (a, b) = ((56.0f32, 152.0f32, 236.0f32), (255.0f32, 128.0f32, 82.0f32));
        let mix = |x: f32, y: f32| (x + (y - x) * t.clamp(0.0, 1.0)).round() as u8;
        let (r, g, bl) = (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2));
        let code = if self.truecolor {
            format!("1;38;2;{r};{g};{bl}")
        } else {
            let c = |v: u8| (u16::from(v) * 5 + 127) / 255;
            format!("1;38;5;{}", 16 + 36 * c(r) + 6 * c(g) + c(bl))
        };
        format!("\x1b[{code}m{text}\x1b[0m")
    }

    /// The SCUPPER wordmark in the brand gradient, with the version, tagline and a subtitle beside it.
    pub fn banner(&self, subtitle: &str) -> String {
        let width = MARK[0].chars().count();
        let paint_row = |row: &str| -> String {
            row.chars()
                .enumerate()
                .map(|(i, ch)| {
                    if ch == ' ' {
                        " ".to_string()
                    } else {
                        self.gradient(&ch.to_string(), i as f32 / (width - 1) as f32)
                    }
                })
                .collect()
        };
        let title = self.bold(concat!("v", env!("CARGO_PKG_VERSION")));
        let tagline = self.dim("dead code, removed with proof");
        format!(
            "  {}   {title}\n  {}   {tagline}\n  {}   {}\n",
            paint_row(MARK[0]),
            paint_row(MARK[1]),
            paint_row(MARK[2]),
            self.dim(subtitle)
        )
    }
}

/// The wordmark: SCUPPER in half-block capitals, three rows high.
pub const MARK: [&str; 3] =
    ["▄▀▀▀ ▄▀▀▀ █  █ █▀▀▄ █▀▀▄ █▀▀▀ █▀▀▄", " ▀▀▄ █    █  █ █▀▀  █▀▀  █▀▀  █▀█ ", "▀▀▀   ▀▀▀  ▀▀  ▀    ▀    ▀▀▀▀ ▀  ▀"];
pub const DOCS: &str = "https://fakiolinho.github.io/scupper/";

/// A table cell: its visible text, plus how to show it (color, link).
#[derive(Clone, Default)]
pub struct Cell {
    pub text: String,
    paint: Option<fn(&Style, &str) -> String>,
    link: Option<String>,
    right: bool,
    /// Cut from the left when too long (paths: keep the file name).
    keep_end: bool,
    /// Wrap onto more lines when too long, instead of cutting (sentences).
    wrap: bool,
}

impl Cell {
    pub fn new(text: impl Into<String>) -> Cell {
        Cell { text: text.into(), ..Default::default() }
    }
    pub fn paint(mut self, f: fn(&Style, &str) -> String) -> Cell {
        self.paint = Some(f);
        self
    }
    pub fn link(mut self, target: Option<String>) -> Cell {
        self.link = target;
        self
    }
    pub fn right(mut self) -> Cell {
        self.right = true;
        self
    }
    pub fn keep_end(mut self) -> Cell {
        self.keep_end = true;
        self
    }
    pub fn wrap(mut self) -> Cell {
        self.wrap = true;
        self
    }
    /// The cell's lines at `width`: wrapped at spaces when it wraps, one line otherwise.
    fn lines(&self, width: usize) -> Vec<Cell> {
        if !self.wrap || self.text.chars().count() <= width {
            return vec![self.clone()];
        }
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in self.text.split(' ') {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if next.chars().count() > width && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = next;
            }
        }
        lines.push(cur);
        lines.into_iter().map(|l| Cell { text: l, wrap: false, ..self.clone() }).collect()
    }
    fn render(&self, st: &Style, width: usize) -> String {
        let mut text = self.text.clone();
        let len = text.chars().count();
        if len > width {
            text = if self.keep_end {
                "…".to_string() + &text.chars().skip(len - width.saturating_sub(1)).collect::<String>()
            } else {
                text.chars().take(width.saturating_sub(1)).collect::<String>() + "…"
            };
        }
        let pad = " ".repeat(width - text.chars().count());
        let shown = st.link(&text, self.link.as_deref());
        let shown = match self.paint {
            Some(f) => f(st, &shown),
            None => shown,
        };
        if self.right { format!("{pad}{shown}") } else { format!("{shown}{pad}") }
    }
}

/// Columns sized to their content, shrinking the widest ones to fit the terminal.
pub fn table(st: &Style, header: &[Cell], rows: &[Vec<Cell>], indent: usize) -> String {
    let n = header.len();
    let mut widths: Vec<usize> = (0..n)
        .map(|i| {
            rows.iter()
                .map(|r| r.get(i).map(|c| c.text.chars().count()).unwrap_or(0))
                .chain([header[i].text.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let boxed = st.layout == Layout::Boxed;
    let overhead = indent + if boxed { 3 * n + 1 } else { 2 * (n - 1) };
    // Columns of sentences wrap, so they share the room: the others are capped at about
    // 30% of the width each, a wrapping column takes what's left (up to what it needs), and
    // any room left over goes back to the capped columns.
    let wraps: Vec<bool> = (0..n).map(|i| rows.iter().any(|r| r.get(i).is_some_and(|c| c.wrap))).collect();
    let avail = st.width.saturating_sub(overhead);
    if widths.iter().sum::<usize>() > avail {
        let natural = widths.clone();
        let cap = (avail * 3 / 10).max(20);
        for i in (0..n).filter(|i| !wraps[*i]) {
            widths[i] = widths[i].min(cap);
        }
        let fixed: usize = (0..n).filter(|i| !wraps[*i]).map(|i| widths[i]).sum();
        let wrapping: Vec<usize> = (0..n).filter(|i| wraps[*i]).collect();
        if !wrapping.is_empty() {
            let share = (avail.saturating_sub(fixed) / wrapping.len()).max(20);
            for &i in &wrapping {
                widths[i] = natural[i].min(share);
            }
        }
        // Spare room back to the capped columns, the most cut first.
        while widths.iter().sum::<usize>() < avail {
            let Some(i) = (0..n).filter(|i| widths[*i] < natural[*i]).max_by_key(|i| natural[*i] - widths[*i]) else {
                break;
            };
            widths[i] += 1;
        }
        // Still too wide (a narrow terminal): shrink whatever is widest.
        while widths.iter().sum::<usize>() > avail {
            let (i, w) = widths.iter().enumerate().max_by_key(|(_, w)| **w).map(|(i, w)| (i, *w)).unwrap();
            if w <= 8 {
                break;
            }
            widths[i] = w - 1;
        }
    }
    let pad = " ".repeat(indent);
    let line = |cells: &[Cell]| -> String {
        let parts: Vec<String> =
            (0..n).map(|i| cells.get(i).cloned().unwrap_or_default().render(st, widths[i])).collect();
        if boxed {
            format!("{pad}{} {} {}", st.dim("│"), parts.join(&format!(" {} ", st.dim("│"))), st.dim("│"))
        } else {
            format!("{pad}{}", parts.join("  ")).trim_end().to_string()
        }
    };
    // A row is as many lines as its tallest wrapped cell.
    let row = |cells: &[Cell]| -> String {
        let split: Vec<Vec<Cell>> =
            (0..n).map(|i| cells.get(i).cloned().unwrap_or_default().lines(widths[i])).collect();
        let height = split.iter().map(Vec::len).max().unwrap_or(1);
        (0..height)
            .map(|k| line(&split.iter().map(|ls| ls.get(k).cloned().unwrap_or_default()).collect::<Vec<_>>()))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let rule = |l: &str, m: &str, r: &str| -> String {
        let segs: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        format!("{pad}{}", st.dim(&format!("{l}{}{r}", segs.join(m))))
    };
    let mut out = Vec::new();
    if boxed {
        out.push(rule("╭", "┬", "╮"));
    }
    out.push(row(&header.iter().cloned().map(|c| c.paint(|s, t| s.bold(t))).collect::<Vec<_>>()));
    if boxed {
        out.push(rule("├", "┼", "┤"));
    }
    for r in rows {
        out.push(row(r));
    }
    if boxed {
        out.push(rule("╰", "┴", "╯"));
    }
    out.join("\n") + "\n"
}

/// Plain text wrapped at spaces to `width`, each line after the first indented by `indent`.
fn wrap_text(text: &str, width: usize, indent: &str) -> String {
    let cell = Cell::new(text).wrap();
    cell.lines(width.saturating_sub(indent.chars().count()).max(20))
        .into_iter()
        .map(|c| c.text)
        .collect::<Vec<_>>()
        .join(&format!("\n{indent}"))
}

/// What a candidate is, short: `Class::member`, a file's name, an export's name.
pub fn what(c: &Candidate) -> String {
    if c.kind == "file" {
        return c.file.rsplit('/').next().unwrap_or(&c.file).to_string();
    }
    if c.language == "php" {
        return c.symbol.rsplit('\\').next().unwrap_or(&c.symbol).to_string();
    }
    c.symbol.split_once('#').map(|(_, n)| n.to_string()).unwrap_or_else(|| c.symbol.clone())
}

fn at(c: &Candidate) -> String {
    match c.line {
        Some(l) => format!("{}:{l}", c.file),
        None => c.file.clone(),
    }
}

/// `scupper scan`'s answer: what to do, then the details.
#[allow(clippy::too_many_arguments)]
pub fn scan(
    r: &ScanResult,
    shown: &[&Candidate],
    limit: usize,
    narrowed: bool,
    full: bool,
    st: &Style,
    links: &Links,
    source: &str,
) -> String {
    let mut o = String::new();
    if st.color {
        o += &st.banner(DOCS);
        o += "\n";
    }
    let root_link = match links {
        Links::Web { base, .. } => Some(base.clone()),
        Links::Local { root } => Some(format!("file://{}", root.display())),
        Links::None => None,
    };
    o += &format!("  {}  {}\n", st.dim("Scanned"), st.link(source, root_link.as_deref()));
    o += &format!(
        "  {}    {}\n",
        st.dim("Stack"),
        wrap_text(&crate::report::stack_line(r), st.width.saturating_sub(11), "           ")
    );
    o += &format!("  {}      {}  {}\n", st.dim("Run"), r.run_id, st.dim(&format!("{:.1}s", r.seconds)));
    for w in &r.warnings {
        o += &format!("  {} {w}\n", st.yellow("warning"));
    }
    for e in &r.errors {
        o += &format!("  {} {e}\n", st.red("error"));
    }

    let count = |t: &str| shown.iter().filter(|c| r.tier(c) == t).count();
    let (a, b, c) = (count("A"), count("B"), count("C"));
    let total = if narrowed { format!(" (of {})", r.candidates.len()) } else { String::new() };
    o += &format!("\n  {}\n\n", st.bold(&format!("{} things look unused{total}", shown.len())));
    let n = |k: usize| format!("{k:>4}");
    o += &format!(
        "  {}  {}  {}\n",
        st.green(&n(a)),
        st.green("safe to remove "),
        st.dim("nothing refers to them, unchanged for a while")
    );
    o += &format!(
        "  {}  {}  {}\n",
        st.yellow(&n(b)),
        st.yellow("check first    "),
        st.dim("probably unused: one question each (below)")
    );
    o += &format!(
        "  {}  {}  {}\n",
        st.dim(&n(c)),
        st.dim("keep           "),
        st.dim("something still uses them: nothing to do")
    );

    o += &format!("\n  {}\n", st.bold("Next"));
    let target = if source.contains(' ') { format!("\"{source}\"") } else { source.to_string() };
    if a > 0 {
        o += &format!(
            "  {} {}\n     {}\n",
            st.green("1."),
            st.code(&format!("scupper fix {target}")),
            st.dim(&wrap_text(
                &format!(
                    "removes the {a} safe item(s) in a private copy, checks the code still builds and passes its tests, and gives you patches to apply. Your repository isn't touched."
                ),
                st.width,
                "     "
            ))
        );
    }
    if b > 0 {
        o += &format!(
            "  {} {}\n     {}\n",
            st.green(if a > 0 { "2." } else { "1." }),
            st.code(&format!("scupper report {target} --out dead-code.md")),
            st.dim(&wrap_text(
                &format!(
                    "a report to review the {b} to check: each has its question. If the answer is \"unused\", delete it yourself; if it's needed, add a `@scupper-keep` comment above it."
                ),
                st.width,
                "     "
            ))
        );
    }
    if a == 0 && b == 0 {
        o += &format!(
            "  {}\n",
            st.dim("Nothing to remove: everything that looks unused is still referenced somewhere.")
        );
    }

    // The breakdown by kind.
    let header: Vec<Cell> = std::iter::once(Cell::new("Kind"))
        .chain(["Remove", "Check", "Keep"].iter().map(|h| Cell::new(*h).right()))
        .collect();
    let mut rows = Vec::new();
    for k in KINDS {
        let per: Vec<usize> =
            TIERS.iter().map(|t| shown.iter().filter(|c| c.kind == *k && r.tier(c) == *t).count()).collect();
        if per.iter().sum::<usize>() > 0 {
            let mut row = vec![Cell::new(k.replace('_', " "))];
            row.extend(per.iter().map(|v| {
                if *v == 0 { Cell::new("·").right().paint(|s, t| s.dim(t)) } else { Cell::new(v.to_string()).right() }
            }));
            rows.push(row);
        }
    }
    o += &format!("\n  {}\n", st.bold("By kind"));
    o += &table(st, &header, &rows, 2);

    if limit == 0 {
        return o;
    }
    let list = |tier: &str| -> Vec<&&Candidate> { shown.iter().filter(|c| r.tier(c) == tier).collect() };
    let mut left = if full { usize::MAX } else { limit };
    let groups: &[(&str, &str, &str)] = if full {
        &[
            ("A", "Safe to remove", "Why it's unused"),
            ("B", "Check first", "The question"),
            ("C", "Keep", "Why it's kept"),
        ]
    } else {
        &[("A", "Safe to remove", "Why it's unused"), ("B", "Check first", "The question")]
    };
    for (tier, title, why_title) in groups {
        let items = list(tier);
        if items.is_empty() || left == 0 {
            continue;
        }
        let head = format!("{title} ({})", items.len());
        o += &format!(
            "\n  {}\n",
            match *tier {
                "A" => st.green(&head),
                "B" => st.yellow(&head),
                _ => st.bold(&head),
            }
        );
        let mut header = vec![Cell::new("What"), Cell::new("Where")];
        if full {
            header.push(Cell::new("Changed"));
        }
        header.push(Cell::new(*why_title));
        let rows: Vec<Vec<Cell>> = items
            .iter()
            .take(left)
            .map(|c| {
                let reasons = r.assessments.get(&c.id()).map(|a| a.reasons.clone()).unwrap_or_default();
                let why = match *tier {
                    "A" => unused_because(c),
                    "B" => reasons.join("; "),
                    _ => reasons.first().cloned().unwrap_or_default(),
                };
                let mut row = vec![
                    Cell::new(format!("{} {}", c.kind.replace('_', " "), what(c))),
                    Cell::new(at(c)).keep_end().link(links.target(&c.file, c.line)),
                ];
                if full {
                    row.push(Cell::new(crate::report::age(&r.evidence_of(c))).paint(|s, t| s.dim(t)));
                }
                row.push(Cell::new(why).wrap().paint(|s, t| s.dim(t)));
                row
            })
            .collect();
        o += &table(st, &header, &rows, 2);
        if items.len() > left {
            o += &format!("  {}\n", st.dim(&format!("… and {} more in `scupper report`", items.len() - left)));
        }
        left = left.saturating_sub(items.len());
    }
    o
}

/// Why a tier A candidate is unused, in a few words.
fn unused_because(c: &Candidate) -> String {
    match c.kind.as_str() {
        "file" => "nothing loads this file",
        "method" | "function" => "never called",
        "property" | "variable" => "never read",
        "class" => "never used",
        "export" | "type" => "never imported",
        _ => "never used",
    }
    .to_string()
}

/// The commit a checkout is at (for links to a remote host).
pub fn head(dir: &Path) -> Option<String> {
    let out = std::process::Command::new("git").args(["rev-parse", "HEAD"]).current_dir(dir).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_follow_the_repository_location() {
        let gh = Links::web("git@github.com:acme/shop.git", "abc123");
        assert_eq!(gh.target("app/A.php", Some(12)).unwrap(), "https://github.com/acme/shop/blob/abc123/app/A.php#L12");
        let gl = Links::web("https://gitlab.com/team/app", "abc");
        assert_eq!(gl.target("a.ts", Some(3)).unwrap(), "https://gitlab.com/team/app/-/blob/abc/a.ts#L3");
        let bb = Links::web("https://user@bitbucket.org/team/app.git", "abc");
        assert_eq!(bb.target("a.py", None).unwrap(), "https://bitbucket.org/team/app/src/abc/a.py");
        assert!(Links::None.target("a", Some(1)).is_none());
    }

    #[test]
    fn links_are_hyperlinks_only_on_a_color_terminal() {
        let mut st = Style::plain(100);
        assert_eq!(st.link("a.php:3", Some("https://x")), "a.php:3");
        st.color = true;
        assert_eq!(st.link("a.php:3", Some("https://x")), "\x1b]8;;https://x\x1b\\a.php:3\x1b]8;;\x1b\\");
    }

    #[test]
    fn long_sentences_wrap_instead_of_being_cut() {
        let header = vec![Cell::new("What"), Cell::new("Why")];
        let why = "changed 8 days ago: it may not be wired up yet; enum values can be stored in databases";
        let rows = vec![vec![Cell::new("enum member AGENT_LEAVE"), Cell::new(why).wrap()]];
        let out = table(&Style::plain(60), &header, &rows, 2);
        assert!(out.lines().all(|l| l.chars().count() <= 60), "{out}");
        assert!(out.lines().count() > 2, "{out}");
        // The Why column, read down: the whole sentence, nothing cut.
        let col = out.lines().next().unwrap().find("Why").unwrap();
        let joined: Vec<String> =
            out.lines().skip(1).map(|l| l.chars().skip(col).collect::<String>().trim().to_string()).collect();
        assert_eq!(joined.join(" "), why, "{out}");
    }

    #[test]
    fn tables_fit_the_width_in_both_styles() {
        let header = vec![Cell::new("What"), Cell::new("Where")];
        let rows = vec![vec![Cell::new("x".repeat(200)), Cell::new("app/Http/Controllers/Some/Long/Path.php:123")]];
        for layout in [Layout::Plain, Layout::Boxed] {
            let st = Style { layout, ..Style::plain(80) };
            let out = table(&st, &header, &rows, 2);
            assert!(out.lines().all(|l| l.chars().count() <= 80), "{out}");
            if layout == Layout::Boxed {
                assert!(out.contains('╭') && out.contains('╯'), "{out}");
            }
        }
    }
}
