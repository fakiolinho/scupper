"""References from installed packages: code a framework or library calls by name.

A class that overrides a framework hook (``$redirectTo``, ``bootUsesUuid``) or
sets a package's option property (``$revisionEnabled``) looks unused to the
project's own analysis, because only ``vendor/`` reads it, often through
``property_exists`` or ``method_exists``. If any installed package names the
member the way code would use it, the candidate is kept.

``vendor/`` is often hundreds of megabytes. One pass with one byte-level
regex collects every identifier used after ``->``, ``::`` or inside quotes,
so the cost doesn't grow with the number of candidates (about 9 s for a
180 MB Laravel vendor directory).
"""

from __future__ import annotations

import os
import re
from pathlib import Path

MAX_HITS = 3
_USE = re.compile(rb"(->|::\$|::|['\"])\s*([A-Za-z_]\w*)(\s*\(|['\"])?")


def _accepts(kind: str, prefix: bytes, suffix: bytes | None) -> bool:
    quoted = prefix in (b"'", b'"')
    if quoted:
        return suffix in (b"'", b'"')
    if kind == "method":
        return suffix is not None and suffix.strip() == b"("
    if kind == "property":
        return prefix == b"::$" or (prefix == b"->" and not (suffix and suffix.strip() == b"("))
    return prefix == b"::"  # constants, enum cases


def references(root: str | Path, members: dict[str, str]) -> dict[str, list[str]]:
    """``{name: kind}`` -> ``{name: ["vendor/pkg/File.php:12", ...]}`` for names a package uses."""
    root = Path(root)
    vendor = root / "vendor"
    if not members or not vendor.is_dir():
        return {}
    wanted = {name.encode(): (name, kind) for name, kind in members.items()}
    found: dict[str, list[str]] = {}
    for dirpath, _, filenames in os.walk(vendor):
        for filename in filenames:
            if not filename.endswith(".php"):
                continue
            path = os.path.join(dirpath, filename)
            try:
                with open(path, "rb") as f:
                    data = f.read()
            except OSError:
                continue
            for m in _USE.finditer(data):
                hit = wanted.get(m.group(2))
                if hit is None:
                    continue
                name, kind = hit
                if len(found.get(name, [])) >= MAX_HITS or not _accepts(kind, m.group(1), m.group(3)):
                    continue
                line = data.count(b"\n", 0, m.start()) + 1
                found.setdefault(name, []).append(f"{os.path.relpath(path, root)}:{line}")
    return found
