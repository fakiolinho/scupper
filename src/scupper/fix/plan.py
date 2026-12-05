"""Change sets: tier A candidates grouped into small, cohesive, reviewable units."""

from __future__ import annotations

import re
from collections import defaultdict
from dataclasses import dataclass, field
from typing import Any

from ..candidates import Candidate

#: Removal kinds the deterministic editor applies. Anything else ("none: ...") is skipped.
REMOVABLE = ("file", "declaration", "export_keyword")
MAX_FILES = 15
MAX_LINES = 300


@dataclass
class ChangeSet:
    name: str
    language: str
    area: str
    candidates: list[Candidate] = field(default_factory=list)

    @property
    def files(self) -> set[str]:
        return {c.file for c in self.candidates}

    @property
    def lines(self) -> int:
        return sum(int(c.details.get("lines") or 1) for c in self.candidates)

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name,
            "language": self.language,
            "area": self.area,
            "files": sorted(self.files),
            "lines": self.lines,
            "candidates": [c.to_dict() for c in self.candidates],
        }


def removable(c: Candidate) -> str | None:
    """Why the deterministic editor won't remove this candidate, or None if it will."""
    if c.kind in ("dependency", "dev_dependency"):
        return "dependencies are never removed automatically"
    removal = str(c.details.get("removal") or "")
    if removal not in REMOVABLE:
        return removal.removeprefix("none: ") or "the engine gave no removal span"
    if removal == "declaration" and not (
        c.details.get("start_byte") is not None and c.details.get("end_byte")
    ):
        return "no byte span"
    if removal == "export_keyword" and not c.details.get("export_keyword_span"):
        return "no `export` span"
    return None


def _area(path: str) -> str:
    parts = path.split("/")[:-1]
    return "/".join(parts[:2]) or "."


def _slug(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-") or "root"


def plan(
    candidates: list[Candidate], max_files: int = MAX_FILES, max_lines: int = MAX_LINES
) -> list[ChangeSet]:
    """Group by language and area (the first two directories), then split by size."""
    groups: dict[tuple[str, str], list[Candidate]] = defaultdict(list)
    for c in candidates:
        groups[(c.language, _area(c.file))].append(c)
    sets: list[ChangeSet] = []
    for (lang, area), items in sorted(groups.items()):
        items.sort(key=lambda c: (c.file, c.line or 0))
        current = ChangeSet("", lang, area)
        chunks = [current]
        for c in items:
            new_files = current.files | {c.file}
            too_big = (
                len(new_files) > max_files or current.lines + int(c.details.get("lines") or 1) > max_lines
            )
            # Keep a file's candidates together.
            if current.candidates and too_big and c.file not in current.files:
                current = ChangeSet("", lang, area)
                chunks.append(current)
            current.candidates.append(c)
        for i, chunk in enumerate(chunks, 1):
            suffix = f"-{i}" if len(chunks) > 1 else ""
            chunk.name = f"{lang}-{_slug(area)}{suffix}"
        sets.extend(chunks)
    return sets
