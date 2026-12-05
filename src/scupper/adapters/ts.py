"""TypeScript/JavaScript: knip finds unused files, exports, types and dependencies."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any

from ..candidates import Candidate
from ..toolchain import KNIP_MIN_NODE, KNIP_VERSION, ToolchainError, node_env

#: knip issue type -> candidate kind. Types not listed aren't dead code
#: (unlisted or unresolved imports, duplicates, binaries) and are only counted.
KNIP_KINDS = {
    "files": "file",
    "exports": "export",
    "nsExports": "export",
    "namespaceMembers": "export",
    "types": "type",
    "nsTypes": "type",
    "enumMembers": "enum_member",
    "classMembers": "class_member",
    "dependencies": "dependency",
    "optionalPeerDependencies": "dependency",
    "devDependencies": "dev_dependency",
}
NOT_DEAD = ("unlisted", "unresolved", "duplicates", "binaries", "catalog", "catalogReferences", "subpaths")


class DetectorError(RuntimeError):
    """A detector ran but failed. The message has its output."""


def run_knip(root: str, node_major: int | None) -> dict[str, Any]:
    """Run knip in the repository and return its JSON report plus any warnings.

    knip runs on the project's Node version when it can. Older projects (Node
    < 20) are analysed with Node 20: knip only reads the code, though it does
    load the project's config files, which then run on the newer Node.
    """
    notes = []
    if node_major is not None and node_major < KNIP_MIN_NODE:
        notes.append(
            f"the project asks for Node {node_major}; knip needs {KNIP_MIN_NODE}+, so it ran on Node {KNIP_MIN_NODE}"
        )
        node_major = KNIP_MIN_NODE
    cmd = ["npx", "--yes", f"knip@{KNIP_VERSION}", "--reporter", "json", "--no-progress", "--no-exit-code"]
    try:
        result = subprocess.run(
            cmd, cwd=root, capture_output=True, text=True, env=node_env(node_major), timeout=900
        )
    except subprocess.TimeoutExpired as exc:
        raise DetectorError("knip ran for more than 15 minutes") from exc
    except FileNotFoundError as exc:
        raise ToolchainError("npx isn't on PATH") from exc
    try:
        report = json.loads(result.stdout)
    except ValueError:
        raise DetectorError(
            f"knip failed (exit {result.returncode}):\n{(result.stderr or result.stdout).strip()[-2000:]}"
        ) from None
    warnings = notes + [line for line in result.stderr.splitlines() if line.strip()]
    return {"report": report, "warnings": warnings, "version": KNIP_VERSION}


def _item_name(item: Any) -> tuple[str, int | None, dict[str, Any]]:
    if isinstance(item, str):
        return item, None, {}
    name = str(item.get("name", ""))
    if ns := item.get("namespace"):
        name = f"{ns}.{name}"
    if parent := item.get("parentSymbol"):
        name = f"{parent}.{name}"
    extra = {k: item[k] for k in ("col", "pos") if k in item}
    return name, item.get("line"), extra


def normalise(raw: dict[str, Any], root: str) -> tuple[list[Candidate], dict[str, int]]:
    """knip's JSON report -> candidates, plus counts of issue types that aren't dead code."""
    candidates: list[Candidate] = []
    skipped: dict[str, int] = {}
    for issue in (raw.get("report") or {}).get("issues") or []:
        file = str(issue.get("file", ""))
        if Path(file).is_absolute():
            file = str(Path(file).relative_to(root))
        for key, items in issue.items():
            if not isinstance(items, list) or key == "owners" or not items:
                continue
            kind = KNIP_KINDS.get(key)
            if kind is None:
                if key in NOT_DEAD:
                    skipped[key] = skipped.get(key, 0) + len(items)
                continue
            for item in items:
                name, line, extra = _item_name(item)
                if kind == "file":
                    symbol, reason = file, "no imports of this file from any entry point"
                elif kind in ("dependency", "dev_dependency"):
                    symbol, reason = name, f"`{name}` is listed in {file} but never imported"
                else:
                    symbol, reason = f"{file}#{name}", f"`{name}` is exported but never imported ({key})"
                candidates.append(
                    Candidate(
                        language="ts",
                        kind=kind,
                        symbol=symbol,
                        file=file,
                        line=line,
                        detector="knip",
                        reason=reason,
                        details={"knip_type": key, **extra},
                    )
                )
    return candidates, skipped
