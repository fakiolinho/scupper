//! `scupper scan`: run the engine, gather evidence, assign tiers. A journaled Jackline run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jackline_core::entry::EffectClass;
use serde_json::{Map, Value, json};

use crate::candidate::Candidate;
use crate::config::Config;
use crate::evidence;
use crate::journal::{Budget, Run};
use crate::tiers::{Assessment, TIERS, assess};

/// The steps a scan may take. Nothing else can run inside it.
pub const TOOLS: &[&str] = &["read_config", "scupper_engine", "gather_evidence"];

pub struct ScanResult {
    pub run_id: String,
    pub root: String,
    /// Sorted by tier, then kind, then file and line.
    pub candidates: Vec<Candidate>,
    pub config: Config,
    pub evidence: Map<String, Value>,
    pub assessments: HashMap<String, Assessment>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// The engine's frameworks and statistics.
    pub engine: Value,
    pub seconds: f64,
}

impl ScanResult {
    pub fn tier(&self, c: &Candidate) -> &str {
        self.assessments.get(&c.id()).map(|a| a.tier.as_str()).unwrap_or("C")
    }

    pub fn in_tier(&self, tier: &str) -> Vec<&Candidate> {
        self.candidates.iter().filter(|c| self.tier(c) == tier).collect()
    }

    pub fn evidence_of(&self, c: &Candidate) -> Map<String, Value> {
        self.evidence.get(&c.id()).and_then(Value::as_object).cloned().unwrap_or_default()
    }

    pub fn to_json(&self) -> Value {
        let tiers: Map<String, Value> = TIERS.iter().map(|t| (t.to_string(), json!(self.in_tier(t).len()))).collect();
        let candidates: Vec<Value> = self
            .candidates
            .iter()
            .map(|c| {
                let mut v = c.to_json();
                let a = self.assessments.get(&c.id());
                v["tier"] = json!(a.map(|a| a.tier.as_str()).unwrap_or("C"));
                v["reasons"] = json!(a.map(|a| a.reasons.clone()).unwrap_or_default());
                v["evidence"] = Value::Object(self.evidence_of(c));
                v
            })
            .collect();
        json!({
            "run_id": self.run_id,
            "root": self.root,
            "config": self.config,
            "tiers": tiers,
            "candidates": candidates,
            "errors": self.errors,
            "warnings": self.warnings,
            "engine": self.engine,
            "seconds": (self.seconds * 10.0).round() / 10.0,
        })
    }
}

/// `scan-20261205-142233-1a2b3c`, in UTC.
pub fn new_run_id(prefix: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since the epoch (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let rand = format!("{:06x}", (now.subsec_nanos() ^ std::process::id().wrapping_mul(2_654_435_761)) & 0xff_ffff);
    format!("{prefix}-{y:04}{m:02}{d:02}-{:02}{:02}{:02}-{rand}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// The scan's steps, run through `run` (live or replayed).
fn agent(run: &mut Run, root: &Path) -> Result<Value, String> {
    let root_s = root.to_string_lossy().to_string();
    crate::progress::start("Reading configuration");
    let config_v = run
        .call("read_config", EffectClass::ReadOnly, json!({ "root": root_s }), || {
            Config::load(root).map(|c| serde_json::to_value(c).unwrap())
        })
        .map_err(|e| e.to_string())?;
    let config: Config = serde_json::from_value(config_v).map_err(|e| e.to_string())?;

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    crate::progress::start("Analysing code");
    let raw = match run.call("scupper_engine", EffectClass::ReadOnly, json!({ "root": root_s }), || {
        Ok(scupper_engine::analyse(root, &["ts", "php", "py"]))
    }) {
        Ok(v) => v,
        Err(e) => {
            errors.push(format!("scupper-engine: {e}"));
            Value::Null
        }
    };
    let mut candidates: Vec<Candidate> = raw
        .get("candidates")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| serde_json::from_value(c.clone()).ok()).collect())
        .unwrap_or_default();
    warnings.extend(
        raw.get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|w| format!("engine: {w}")),
    );
    let files: u64 = raw
        .pointer("/stats/languages")
        .and_then(Value::as_object)
        .map(|l| l.values().filter_map(|v| v["files"].as_u64()).sum())
        .unwrap_or(0);
    crate::progress::label(format!(
        "Analysed {} files: {} candidates",
        crate::report::thousands(files),
        candidates.len()
    ));
    crate::progress::finish();
    let engine = json!({ "frameworks": raw.get("frameworks"), "languages": raw.pointer("/stats/languages"), "total_ms": raw.pointer("/stats/total_ms") });

    let mut evidence = Map::new();
    let mut assessments = Map::new();
    if !candidates.is_empty() {
        let laravel = raw.get("frameworks").and_then(Value::as_array).is_some_and(|f| f.iter().any(|x| x == "laravel"));
        let ids: Vec<String> = candidates.iter().map(Candidate::id).collect();
        let ev = run
            .call("gather_evidence", EffectClass::ReadOnly, json!({ "root": root_s, "candidates": ids }), || {
                Ok(Value::Object(evidence::gather(root, &candidates, &config, laravel)))
            })
            .map_err(|e| e.to_string())?;
        evidence = ev.as_object().cloned().unwrap_or_default();
        for c in &candidates {
            let ev = evidence.get(&c.id()).and_then(Value::as_object).cloned().unwrap_or_default();
            assessments.insert(c.id(), serde_json::to_value(assess(c, &ev, &config)).unwrap());
        }
    }
    crate::progress::finish();
    candidates.sort_by_key(|c| (c.kind_order(), c.file.clone(), c.line.unwrap_or(0), c.symbol.clone()));
    Ok(json!({
        "config": config,
        "candidates": candidates,
        "evidence": evidence,
        "assessments": assessments,
        "errors": errors,
        "warnings": warnings,
        "engine": engine,
    }))
}

fn result(run_id: &str, root: &str, value: &Value, seconds: f64) -> ScanResult {
    let assessments: HashMap<String, Assessment> = value["assessments"]
        .as_object()
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), serde_json::from_value(v.clone()).ok()?))).collect())
        .unwrap_or_default();
    let mut candidates: Vec<Candidate> = serde_json::from_value(value["candidates"].clone()).unwrap_or_default();
    let tier_of = |c: &Candidate| {
        let t = assessments.get(&c.id()).map(|a| a.tier.as_str()).unwrap_or("C");
        TIERS.iter().position(|x| *x == t).unwrap_or(2)
    };
    candidates.sort_by_key(|c| (tier_of(c), c.kind_order(), c.file.clone(), c.line.unwrap_or(0), c.symbol.clone()));
    let strings = |k: &str| -> Vec<String> {
        value[k]
            .as_array()
            .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    ScanResult {
        run_id: run_id.to_string(),
        root: root.to_string(),
        candidates,
        config: serde_json::from_value(value["config"].clone()).unwrap_or_default(),
        evidence: value["evidence"].as_object().cloned().unwrap_or_default(),
        assessments,
        errors: strings("errors"),
        warnings: strings("warnings"),
        engine: value["engine"].clone(),
        seconds,
    }
}

pub fn scan(root: &Path, journal: &Path) -> Result<ScanResult, String> {
    let root: PathBuf = root.canonicalize().map_err(|_| format!("not a directory: {}", root.display()))?;
    let started = Instant::now();
    let run_id = new_run_id("scan");
    let root_s = root.to_string_lossy().to_string();
    let mut run = Run::start(journal, &run_id, json!({ "root": root_s }), TOOLS, Budget { minutes: 45, steps: 10 })
        .map_err(|e| e.to_string())?;
    match agent(&mut run, &root) {
        Ok(value) => {
            run.finish(&value).map_err(|e| e.to_string())?;
            Ok(result(&run_id, &root_s, &value, started.elapsed().as_secs_f64()))
        }
        Err(e) => {
            run.fail(&e);
            Err(format!("scan {run_id} failed: {e}"))
        }
    }
}

/// Re-run a recorded scan offline: nothing executes, every step's recorded result is reused.
pub fn replay(journal: &Path, run_id: &str) -> Result<ScanResult, String> {
    let started = Instant::now();
    let (mut run, input) = Run::replay(journal, run_id, TOOLS).map_err(|e| e.to_string())?;
    let root_s = input["root"].as_str().unwrap_or("").to_string();
    let value = agent(&mut run, Path::new(&root_s))?;
    run.finish(&value).map_err(|e| e.to_string())?;
    Ok(result(run_id, &root_s, &value, started.elapsed().as_secs_f64()))
}
