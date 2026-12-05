"""``scupper scan``: detect the stack, run the detectors, gather evidence, assign tiers.

The scan runs as a Jackline run. Each detector is a read-only tool, called
through a capability, under a time and step budget, and journaled, so a scan
can be replayed offline (``scupper replay``) to show exactly what the
detectors reported. Later stages (removal, fixers, reviewers) run under the
same kernel with narrower capabilities.
"""

from __future__ import annotations

import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import jackline as jl

from . import config as config_mod
from . import evidence as evidence_mod
from . import stack as stack_mod
from .adapters import engine, php, ts
from .candidates import Candidate, sort_key
from .tiers import TIERS, Assessment, assess
from .toolchain import ToolchainError

SCAN_BUDGET = jl.Budget(minutes=45, steps=10)


@jl.tool(effect="read_only", output=jl.trusted())
def detect_stack(root: str) -> dict:
    """Read the repository's manifests (package.json, composer.json, .nvmrc)."""
    return stack_mod.detect(root).to_dict()


@jl.tool(effect="read_only", output=jl.trusted())
def knip(root: str, node_major: int | None) -> dict:
    """Run knip, pinned to Scupper's version, in the repository."""
    return ts.run_knip(root, node_major)


@jl.tool(effect="read_only", output=jl.trusted())
def shipmonk(root: str, source_dirs: list) -> dict:
    """Run PHPStan with shipmonk's dead-code-detector against the repository."""
    return php.run_shipmonk(root, list(source_dirs))


@jl.tool(effect="read_only", output=jl.trusted())
def read_config(root: str) -> dict:
    """Read the repository's scupper.toml, or the defaults."""
    return config_mod.load(root).to_dict()


@jl.tool(effect="read_only", output=jl.trusted())
def gather_evidence(root: str, candidates: list, config: dict, laravel_app: bool) -> dict:
    """Text references, git history and framework wiring for each candidate."""
    found = [Candidate.from_dict(c) for c in candidates]
    return evidence_mod.gather(root, found, config_mod.Config.from_dict(config), laravel_app)


@jl.tool(effect="read_only", output=jl.trusted())
def scupper_engine(root: str) -> dict:
    """Run Scupper's own analysis engine (TS/JS, PHP, Python) on the repository."""
    return engine.run_engine(root)


TOOLS = [detect_stack, read_config, scupper_engine, knip, shipmonk, gather_evidence]

#: Which analysis finds candidates: Scupper's own engine (the default), the
#: third-party detectors it replaces (knip, PHPStan + shipmonk), or both.
DETECTORS = ("engine", "legacy", "both")


async def scan_agent(run: jl.Run, root: str, detectors: str = "engine") -> dict[str, Any]:
    """The scan as an agent function. Pure orchestration: every outside call goes through ``run``."""
    stack = stack_mod.Stack.from_dict(run.reveal(await run.call(detect_stack, root=root)))
    config = config_mod.Config.from_dict(run.reveal(await run.call(read_config, root=root)))
    candidates: list[dict[str, Any]] = []
    skipped: dict[str, dict[str, int]] = {}
    errors: list[str] = []
    warnings: list[str] = list(stack.notes)

    engine_stats: dict[str, Any] = {}
    if detectors in ("engine", "both"):
        try:
            raw = run.reveal(await run.call(scupper_engine, root=root))
            candidates += [c.to_dict() for c in engine.normalise(raw)]
            engine_stats = {"frameworks": raw.get("frameworks"), **(raw.get("stats") or {})}
            warnings += [f"engine: {w}" for w in raw.get("warnings") or []]
        except jl.EffectFailed as exc:
            errors.append(f"scupper-engine: {exc.message}")
        # The engine doesn't need installs; those notes are for the legacy detectors.
        if detectors == "engine":
            warnings = [w for w in warnings if "is missing: run" not in w]

    legacy = detectors in ("legacy", "both")
    if legacy and stack.ts is not None and stack.ts.node_modules:
        try:
            raw = run.reveal(await run.call(knip, root=root, node_major=stack.ts.node_major))
            found, skipped["knip"] = ts.normalise(raw, root)
            # knip still reports when it fails to load a config file, but it may
            # then not know all entry points: nothing from such a run is tier A.
            config_errors = [w for w in raw.get("warnings") or [] if w.startswith("ERROR: Error loading")]
            for c in found:
                d = c.to_dict()
                if config_errors:
                    d["details"]["detector_error"] = config_errors[0].removeprefix("ERROR: ")
                candidates.append(d)
            warnings += [f"knip: {w}" for w in raw.get("warnings") or []]
        except jl.EffectFailed as exc:
            errors.append(f"knip: {exc.message}")

    if legacy and stack.php is not None and stack.php.vendor:
        try:
            raw = run.reveal(await run.call(shipmonk, root=root, source_dirs=stack.php.source_dirs))
            found, skipped["phpstan"] = php.normalise(raw, root, stack.php.source_dirs)
            candidates += [c.to_dict() for c in found]
        except jl.EffectFailed as exc:
            errors.append(f"shipmonk: {exc.message}")

    evidence: dict[str, Any] = {}
    assessments: dict[str, dict[str, Any]] = {}
    if candidates:
        laravel_app = stack.php is not None and "laravel" in stack.php.frameworks
        evidence = run.reveal(
            await run.call(
                gather_evidence,
                root=root,
                candidates=candidates,
                config=config.to_dict(),
                laravel_app=laravel_app,
            )
        )
        for c in candidates:
            cand = Candidate.from_dict(c)
            assessments[cand.id] = assess(cand, evidence.get(cand.id, {}), config).to_dict()

    return {
        "stack": stack.to_dict(),
        "config": config.to_dict(),
        "candidates": candidates,
        "evidence": evidence,
        "assessments": assessments,
        "skipped": skipped,
        "errors": errors,
        "warnings": warnings,
        "detectors": detectors,
        "engine": engine_stats,
    }


class ScanFailed(RuntimeError):
    """The scan run itself failed (for example, a broken scupper.toml)."""


@dataclass
class ScanResult:
    run_id: str
    root: str
    stack: stack_mod.Stack
    #: Sorted by tier, then kind, then file.
    candidates: list[Candidate]
    config: config_mod.Config = field(default_factory=config_mod.Config)
    evidence: dict[str, dict[str, Any]] = field(default_factory=dict)
    assessments: dict[str, Assessment] = field(default_factory=dict)
    #: Per detector: counts of reported issues that aren't dead code.
    skipped: dict[str, dict[str, int]] = field(default_factory=dict)
    errors: list[str] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)
    seconds: float = 0.0
    detectors: str = "engine"
    #: The engine's statistics: files, lines and entry files per language, timings.
    engine: dict[str, Any] = field(default_factory=dict)

    def tier(self, c: Candidate) -> str:
        a = self.assessments.get(c.id)
        return a.tier if a else "C"

    def in_tier(self, tier: str) -> list[Candidate]:
        return [c for c in self.candidates if self.tier(c) == tier]

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "root": self.root,
            "stack": self.stack.to_dict(),
            "config": self.config.to_dict(),
            "tiers": {t: len(self.in_tier(t)) for t in TIERS},
            "candidates": [
                {
                    **c.to_dict(),
                    **(self.assessments[c.id].to_dict() if c.id in self.assessments else {"tier": "C"}),
                    "evidence": self.evidence.get(c.id, {}),
                }
                for c in self.candidates
            ],
            "skipped": self.skipped,
            "errors": self.errors,
            "warnings": self.warnings,
            "seconds": round(self.seconds, 1),
            "detectors": self.detectors,
            "engine": self.engine,
        }


def _result(run_id: str, root: str, value: dict[str, Any], seconds: float) -> ScanResult:
    assessments = {k: Assessment(**v) for k, v in (value.get("assessments") or {}).items()}

    def key(c: Candidate) -> tuple:
        tier = assessments[c.id].tier if c.id in assessments else "C"
        return (TIERS.index(tier), *sort_key(c))

    return ScanResult(
        run_id=run_id,
        root=root,
        stack=stack_mod.Stack.from_dict(value["stack"]),
        candidates=sorted((Candidate.from_dict(c) for c in value["candidates"]), key=key),
        config=config_mod.Config.from_dict(value.get("config") or {}),
        evidence=value.get("evidence") or {},
        assessments=assessments,
        skipped=value["skipped"],
        errors=value["errors"],
        warnings=value["warnings"],
        seconds=seconds,
        detectors=value.get("detectors", "legacy"),
        engine=value.get("engine") or {},
    )


async def scan(root: str | Path, journal: str | Path, detectors: str = "engine") -> ScanResult:
    root = str(Path(root).resolve())
    if not Path(root).is_dir():
        raise ToolchainError(f"not a directory: {root}")
    run_id = f"scan-{time.strftime('%Y%m%d-%H%M%S')}-{uuid.uuid4().hex[:6]}"
    started = time.monotonic()
    if detectors not in DETECTORS:
        raise ValueError(f"detectors must be one of {', '.join(DETECTORS)}")
    result = await jl.start(
        scan_agent, root, detectors, run_id=run_id, journal=str(journal), budget=SCAN_BUDGET, grants=TOOLS
    )
    if result.status != "completed":
        raise ScanFailed(f"scan {run_id} {result.status}: {result.error}")
    return _result(run_id, root, result.value, time.monotonic() - started)


async def replay(run_id: str, journal: str | Path) -> ScanResult:
    """Re-run a recorded scan offline: no detector runs, same candidates."""
    started = time.monotonic()
    result = await jl.replay(scan_agent, run_id, journal=str(journal))
    root = result.value["stack"]["root"]
    return _result(run_id, root, result.value, time.monotonic() - started)
