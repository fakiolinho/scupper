//! A live progress line on stderr: a spinner, the current step, a count and
//! percentage when there is one, and the elapsed time. Finished steps stay on
//! screen with their timing.
//!
//! Only in a terminal (and not with `SCUPPER_NO_PROGRESS` set), so piped and
//! `--json` output stays clean.

use std::io::{IsTerminal, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Step {
    label: String,
    done: usize,
    total: usize,
    started: Instant,
}

static STEP: Mutex<Option<Step>> = Mutex::new(None);
static TICKER: AtomicBool = AtomicBool::new(false);
const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn enabled() -> bool {
    std::io::stderr().is_terminal() && std::env::var_os("SCUPPER_NO_PROGRESS").is_none()
}

fn line(step: &Step, frame: &str) -> String {
    let secs = step.started.elapsed().as_secs();
    let elapsed = if secs >= 60 { format!("{}m {:02}s", secs / 60, secs % 60) } else { format!("{secs}s") };
    match (step.done * 100).checked_div(step.total) {
        Some(pct) => format!("{frame} {}  {}/{}  {pct}%  ({elapsed})", step.label, step.done, step.total),
        None => format!("{frame} {}  ({elapsed})", step.label),
    }
}

fn draw(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "\r\x1b[2K{text}");
    let _ = err.flush();
}

fn ticker() {
    if TICKER.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut i = 0;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(guard) = STEP.lock()
                && let Some(step) = guard.as_ref()
            {
                draw(&line(step, FRAMES[i % FRAMES.len()]));
            }
            i += 1;
        }
    });
}

/// Start a step (finishing the one before, if any).
pub fn start(label: impl Into<String>) {
    if !enabled() {
        return;
    }
    finish();
    *STEP.lock().unwrap() = Some(Step { label: label.into(), done: 0, total: 0, started: Instant::now() });
    ticker();
}

/// How far the current step is.
pub fn set(done: usize, total: usize) {
    if let Ok(mut guard) = STEP.lock()
        && let Some(step) = guard.as_mut()
    {
        step.done = done;
        step.total = total;
    }
}

/// Rename the current step without restarting its clock.
pub fn label(label: impl Into<String>) {
    if let Ok(mut guard) = STEP.lock()
        && let Some(step) = guard.as_mut()
    {
        step.label = label.into();
    }
}

/// Finish the current step: it stays on screen with a tick and its time.
pub fn finish() {
    let Some(step) = STEP.lock().ok().and_then(|mut g| g.take()) else { return };
    let secs = step.started.elapsed().as_secs_f64();
    let count = if step.total > 0 { format!(" ({} of {})", step.done, step.total) } else { String::new() };
    draw(&format!("✔ {}{count} ({secs:.1}s)\n", step.label));
}

/// Clear the line without marking a step done (before printing results or an error).
pub fn clear() {
    if STEP.lock().ok().and_then(|mut g| g.take()).is_some() {
        draw("");
    }
}
