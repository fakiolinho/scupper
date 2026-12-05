"""PHP: PHPStan with shipmonk's dead-code-detector finds unused methods,
properties, constants and enum cases, with Laravel and Symfony awareness.

PHPStan runs from Scupper's own tool directory and loads the project's
autoloader, so nothing is installed into the project.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path
from typing import Any

from ..candidates import Candidate
from ..toolchain import PHPSTAN_VERSION, SHIPMONK_VERSION, cache_dir, php_tools_dir
from .ts import DetectorError

#: Directories outside the autoloaded sources whose code *uses* things, so
#: they must be analysed, but whose own members aren't reported.
USAGE_DIRS = ("app", "src", "routes", "config", "database", "bootstrap", "tests", "lib")

SHIPMONK_KINDS = {
    "shipmonk.deadMethod": "method",
    "shipmonk.deadConstant": "constant",
    "shipmonk.deadEnumCase": "enum_member",
    "shipmonk.deadProperty.neverRead": "property",
    "shipmonk.deadProperty.neverWritten": "property",
}
_SYMBOL = re.compile(r"((?:[A-Za-z_][\w]*\\)*[A-Za-z_][\w]*::\$?[A-Za-z_]\w*)")


def phpstan_config(root: str, source_dirs: list[str]) -> Path:
    """Write a PHPStan config for this repository into Scupper's cache and return its path."""
    tools = php_tools_dir()
    key = hashlib.sha1(root.encode()).hexdigest()[:12]
    work = cache_dir() / "phpstan" / key
    work.mkdir(parents=True, exist_ok=True)
    paths = [d for d in dict.fromkeys([*source_dirs, *USAGE_DIRS]) if (Path(root) / d).is_dir()]
    rules = tools / "vendor" / "shipmonk" / "dead-code-detector" / "rules.neon"
    lines = [
        "includes:",
        f"  - {json.dumps(str(rules))}",
        "parameters:",
        "  level: 0",
        f"  tmpDir: {json.dumps(str(work / 'tmp'))}",
        "  reportUnmatchedIgnoredErrors: false",
        "  paths:",
        *[f"    - {json.dumps(str(Path(root) / p))}" for p in paths],
    ]
    config = work / "phpstan.neon"
    config.write_text("\n".join(lines) + "\n")
    return config


def run_shipmonk(root: str, source_dirs: list[str]) -> dict[str, Any]:
    """Run PHPStan with the dead-code rules and return its JSON report."""
    config = phpstan_config(root, source_dirs)
    phpstan = php_tools_dir() / "vendor" / "bin" / "phpstan"
    cmd = [
        "php",
        "-d",
        "memory_limit=4G",
        str(phpstan),
        "analyse",
        "-c",
        str(config),
        f"--autoload-file={Path(root) / 'vendor' / 'autoload.php'}",
        "--error-format=json",
        "--no-progress",
    ]
    try:
        result = subprocess.run(cmd, cwd=root, capture_output=True, text=True, timeout=1800)
    except subprocess.TimeoutExpired as exc:
        raise DetectorError("PHPStan ran for more than 30 minutes") from exc
    try:
        report = json.loads(result.stdout)
    except ValueError:
        raise DetectorError(
            f"PHPStan failed (exit {result.returncode}):\n{(result.stderr or result.stdout).strip()[-2000:]}"
        ) from None
    return {"report": report, "versions": {"phpstan": PHPSTAN_VERSION, "shipmonk": SHIPMONK_VERSION}}


def _relative(path: str, root: str) -> str:
    path = path.split(" (in context of", 1)[0]
    p = Path(path)
    return str(p.relative_to(root)) if p.is_absolute() and p.is_relative_to(root) else path


def normalise(
    raw: dict[str, Any], root: str, source_dirs: list[str]
) -> tuple[list[Candidate], dict[str, int]]:
    """PHPStan's JSON report -> candidates in the project's own sources.

    Other PHPStan errors aren't dead code; they're counted by identifier,
    because many of them (unknown classes, functions) mean the analysis was
    incomplete for that file.
    """
    report = raw.get("report") or {}
    candidates: list[Candidate] = []
    other: dict[str, int] = {}
    for path, data in (report.get("files") or {}).items():
        file = _relative(path, root)
        in_sources = any(file == d or file.startswith(d + "/") for d in source_dirs)
        # Errors that aren't dead code mean PHPStan couldn't fully analyse this file.
        gaps = sum(
            1
            for msg in data.get("messages") or []
            if not str(msg.get("identifier") or "unknown").startswith("shipmonk.")
        )
        for msg in data.get("messages") or []:
            ident = msg.get("identifier") or "unknown"
            kind = SHIPMONK_KINDS.get(ident)
            if kind is None:
                if ident.startswith("shipmonk."):
                    kind = "class_member"
                else:
                    other[ident] = other.get(ident, 0) + 1
                    continue
            if not in_sources:
                continue
            text = str(msg.get("message", ""))
            m = _SYMBOL.search(text)
            symbol = m.group(1) if m else f"{file}:{msg.get('line')}"
            candidates.append(
                Candidate(
                    language="php",
                    kind=kind,
                    symbol=symbol,
                    file=file,
                    line=msg.get("line"),
                    detector="shipmonk",
                    reason=text,
                    details={
                        "identifier": ident,
                        **({"tip": msg["tip"]} if msg.get("tip") else {}),
                        **({"analysis_errors_in_file": gaps} if gaps else {}),
                    },
                )
            )
    if errors := report.get("errors"):
        other["phpstan.internal"] = len(errors)
    return candidates, other
