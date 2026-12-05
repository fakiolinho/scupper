//! Scupper's runs on the Jackline kernel.
//!
//! Every step of a scan (and later a fix) that touches the outside world is a
//! tool effect: granted by name, proposed to the kernel, journaled before and
//! after it runs, under a budget. Replaying a run executes nothing: the
//! kernel returns each step's recorded result, so `scupper replay` shows
//! exactly what a past scan saw.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use jackline_budget::Ledger;
use jackline_core::entry::{BudgetConfig, EffectClass, Outcome};
use jackline_core::kernel::{EffectRequest, InputRef, Proposal, Replayed};
use jackline_core::pricing::PriceBook;
use jackline_core::{Kernel, KernelError};
use jackline_journal::SqliteStore;
use jackline_policy::Policy;
use serde_json::Value;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Debug)]
pub enum JournalError {
    Kernel(Box<KernelError>),
    /// A tool failed (live), or failed in the recording (replay).
    Tool {
        tool: String,
        message: String,
    },
    Refused {
        tool: String,
        message: String,
    },
}

impl std::fmt::Display for JournalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JournalError::Kernel(e) => write!(f, "{e}"),
            JournalError::Tool { tool, message } => write!(f, "{tool} failed: {message}"),
            JournalError::Refused { tool, message } => write!(f, "{tool} was refused: {message}"),
        }
    }
}

impl From<KernelError> for JournalError {
    fn from(e: KernelError) -> Self {
        JournalError::Kernel(Box::new(e))
    }
}

pub struct Run {
    kernel: Kernel,
    /// The kernel's key for this run (the run id, or a replay key).
    key: String,
    caps: Vec<(String, u32)>,
}

pub struct Budget {
    pub minutes: u64,
    pub steps: u64,
}

fn open(journal: &Path) -> Result<Kernel, JournalError> {
    if let Some(dir) = journal.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let store = SqliteStore::open(journal).map_err(|e| JournalError::from(KernelError::Store(e)))?;
    Ok(Kernel::new(Arc::new(store)))
}

impl Run {
    /// Start recording a new run that may use only `tools`.
    pub fn start(
        journal: &Path,
        run_id: &str,
        input: Value,
        tools: &[&str],
        budget: Budget,
    ) -> Result<Run, JournalError> {
        let mut kernel = open(journal)?;
        let now = now_ms();
        let mut cfg = BudgetConfig { deadline_ms: Some(now + budget.minutes * 60_000), ..BudgetConfig::default() };
        cfg.limits.steps = Some(budget.steps);
        kernel.start_run(
            run_id,
            input,
            Some(format!("scupper {}", env!("CARGO_PKG_VERSION"))),
            now,
            cfg,
            PriceBook::default(),
            Policy::default(),
            Some(tools.iter().map(|t| t.to_string()).collect()),
            false,
        )?;
        let mut run = Run { kernel, key: run_id.to_string(), caps: Vec::new() };
        run.grant(tools)?;
        Ok(run)
    }

    /// Open a recorded run for offline replay. Returns the run and its recorded input.
    pub fn replay(journal: &Path, run_id: &str, tools: &[&str]) -> Result<(Run, Value), JournalError> {
        let mut kernel = open(journal)?;
        let key = format!("replay:{run_id}:{}", now_ms());
        let input = kernel.open_replay(run_id, &key)?;
        let mut run = Run { kernel, key, caps: Vec::new() };
        run.grant(tools)?;
        Ok((run, input))
    }

    fn grant(&mut self, tools: &[&str]) -> Result<(), JournalError> {
        for t in tools {
            let cap = self.kernel.grant(&self.key, Ledger::ROOT, t, None)?;
            self.caps.push((t.to_string(), cap));
        }
        Ok(())
    }

    /// Run one step through the kernel: journaled live, read back from the recording in replay.
    pub fn call(
        &mut self,
        tool: &str,
        class: EffectClass,
        args: Value,
        execute: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, JournalError> {
        let cap = self.caps.iter().find(|(t, _)| t == tool).map(|(_, c)| *c);
        let mut req = EffectRequest::basic("root", "tool", tool, args);
        req.effect_class = class;
        req.capability = cap;
        req.now_ms = now_ms();
        match self.kernel.propose(&self.key, req)? {
            Proposal::Allowed { effect_id, .. } => {
                let outcome = execute();
                match outcome {
                    Ok(value) => {
                        let id =
                            self.kernel.complete(&self.key, effect_id, Outcome::Ok { value: value.clone() }, None)?;
                        let _ = id;
                        Ok(value)
                    }
                    Err(message) => {
                        self.kernel.complete(
                            &self.key,
                            effect_id,
                            Outcome::Error { error_type: "ToolError".into(), message: message.clone() },
                            None,
                        )?;
                        Err(JournalError::Tool { tool: tool.into(), message })
                    }
                }
            }
            Proposal::Replayed { result: Replayed::Ok { value_id }, .. } => {
                Ok(self.kernel.value(&self.key, &InputRef { value_id, field: None })?)
            }
            Proposal::Replayed { result: Replayed::Error { message, .. }, .. } => {
                Err(JournalError::Tool { tool: tool.into(), message })
            }
            Proposal::Refused { refusal, .. } => {
                Err(JournalError::Refused { tool: tool.into(), message: refusal.message })
            }
            other => Err(JournalError::Refused {
                tool: tool.into(),
                message: format!("unexpected kernel answer: {other:?}"),
            }),
        }
    }

    /// End the run. In replay, this checks every recorded step was made and the output matches.
    pub fn finish(mut self, output: &Value) -> Result<(), JournalError> {
        self.kernel.end_run(&self.key, "completed", Some(output.clone()), None)?;
        self.kernel.close(&self.key);
        Ok(())
    }

    pub fn fail(mut self, error: &str) {
        let _ = self.kernel.end_run(&self.key, "failed", None, Some(error.to_string()));
        self.kernel.close(&self.key);
    }
}
