"""Scupper's own analysis engine (``engine/``, Rust): TS/JS, PHP and Python.

The engine parses the repository with tree-sitter and runs whole-graph
reachability from entry points. It needs no project install (no
``node_modules``, ``vendor`` or virtualenv) and writes nothing.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Any

from ..candidates import Candidate
from ..toolchain import ToolchainError
from .ts import DetectorError

_REPO = Path(__file__).resolve().parents[3]


def binary() -> str:
    """The engine binary: ``$SCUPPER_ENGINE``, this checkout's release build, or ``scupper-engine`` on PATH."""
    if env := os.environ.get("SCUPPER_ENGINE"):
        return env
    for build in ("release", "debug"):
        candidate = _REPO / "engine" / "target" / build / "scupper-engine"
        if candidate.is_file():
            return str(candidate)
    if found := shutil.which("scupper-engine"):
        return found
    raise ToolchainError(
        "scupper-engine isn't built: run `cargo build --release --manifest-path engine/Cargo.toml` "
        "(or set SCUPPER_ENGINE to its path)"
    )


def run_engine(root: str) -> dict[str, Any]:
    try:
        result = subprocess.run([binary(), "analyse", root], capture_output=True, text=True, timeout=1800)
    except subprocess.TimeoutExpired as exc:
        raise DetectorError("scupper-engine ran for more than 30 minutes") from exc
    if result.returncode != 0:
        raise DetectorError(
            f"scupper-engine failed (exit {result.returncode}):\n{result.stderr.strip()[-2000:]}"
        )
    try:
        return json.loads(result.stdout)
    except ValueError:
        raise DetectorError(
            f"scupper-engine printed something that isn't JSON:\n{result.stdout[:500]}"
        ) from None


def normalise(raw: dict[str, Any]) -> list[Candidate]:
    out = []
    for c in raw.get("candidates") or []:
        details = dict(c.get("details") or {})
        out.append(
            Candidate(
                language=c["language"],
                kind=c["kind"],
                symbol=c["symbol"],
                file=c["file"],
                line=c.get("line"),
                detector="scupper",
                reason=c["reason"],
                details=details,
            )
        )
    return out
