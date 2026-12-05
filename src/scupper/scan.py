"""``scupper scan``: detect the stack, run the detectors, normalise candidates.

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

from . import stack as stack_mod
from .adapters import php, ts
from .candidates import Candidate, sort_key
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


TOOLS = [detect_stack, knip, shipmonk]


async def scan_agent(run: jl.Run, root: str) -> dict[str, Any]:
    """The scan as an agent function. Pure orchestration: every outside call goes through ``run``."""
    stack = stack_mod.Stack.from_dict(run.reveal(await run.call(detect_stack, root=root)))
    candidates: list[dict[str, Any]] = []
    skipped: dict[str, dict[str, int]] = {}
    errors: list[str] = []
    warnings: list[str] = list(stack.notes)

    if stack.ts is not None and stack.ts.node_modules:
        try:
            raw = run.reveal(await run.call(knip, root=root, node_major=stack.ts.node_major))
            found, skipped["knip"] = ts.normalise(raw, root)
            candidates += [c.to_dict() for c in found]
            warnings += [f"knip: {w}" for w in raw.get("warnings") or []]
        except jl.EffectFailed as exc:
            errors.append(f"knip: {exc.message}")

    if stack.php is not None and stack.php.vendor:
        try:
            raw = run.reveal(await run.call(shipmonk, root=root, source_dirs=stack.php.source_dirs))
            found, skipped["phpstan"] = php.normalise(raw, root, stack.php.source_dirs)
            candidates += [c.to_dict() for c in found]
        except jl.EffectFailed as exc:
            errors.append(f"shipmonk: {exc.message}")

    return {
        "stack": stack.to_dict(),
        "candidates": candidates,
        "skipped": skipped,
        "errors": errors,
        "warnings": warnings,
    }


@dataclass
class ScanResult:
    run_id: str
    root: str
    stack: stack_mod.Stack
    candidates: list[Candidate]
    #: Per detector: counts of reported issues that aren't dead code.
    skipped: dict[str, dict[str, int]] = field(default_factory=dict)
    errors: list[str] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)
    seconds: float = 0.0

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "root": self.root,
            "stack": self.stack.to_dict(),
            "candidates": [c.to_dict() for c in self.candidates],
            "skipped": self.skipped,
            "errors": self.errors,
            "warnings": self.warnings,
            "seconds": round(self.seconds, 1),
        }


def _result(run_id: str, root: str, value: dict[str, Any], seconds: float) -> ScanResult:
    return ScanResult(
        run_id=run_id,
        root=root,
        stack=stack_mod.Stack.from_dict(value["stack"]),
        candidates=sorted((Candidate.from_dict(c) for c in value["candidates"]), key=sort_key),
        skipped=value["skipped"],
        errors=value["errors"],
        warnings=value["warnings"],
        seconds=seconds,
    )


async def scan(root: str | Path, journal: str | Path) -> ScanResult:
    root = str(Path(root).resolve())
    if not Path(root).is_dir():
        raise ToolchainError(f"not a directory: {root}")
    run_id = f"scan-{time.strftime('%Y%m%d-%H%M%S')}-{uuid.uuid4().hex[:6]}"
    started = time.monotonic()
    result = await jl.start(
        scan_agent, root, run_id=run_id, journal=str(journal), budget=SCAN_BUDGET, grants=TOOLS
    )
    if result.status != "completed":
        raise RuntimeError(f"scan {run_id} {result.status}: {result.error}")
    return _result(run_id, root, result.value, time.monotonic() - started)


async def replay(run_id: str, journal: str | Path) -> ScanResult:
    """Re-run a recorded scan offline: no detector runs, same candidates."""
    started = time.monotonic()
    result = await jl.replay(scan_agent, run_id, journal=str(journal))
    root = result.value["stack"]["root"]
    return _result(run_id, root, result.value, time.monotonic() - started)
