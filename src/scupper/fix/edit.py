"""The deterministic editor: removes candidates from a checkout, and only removes.

Every edit is a deletion of bytes the engine located (a file, a declaration
with its comment block, an `export` keyword, an import a removal orphaned).
`check_deletion_only` then proves it: every edited file's new text must be a
subsequence of its old text. Anything else is refused.
"""

from __future__ import annotations

import json
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from ..adapters import engine
from ..candidates import Candidate

COMMENT_STARTS = (b"//", b"#", b"/*", b"*", b"@")


class EditRefused(RuntimeError):
    """An edit would add or change text instead of only deleting it."""


@dataclass
class EditResult:
    removed: list[Candidate] = field(default_factory=list)
    skipped: list[tuple[Candidate, str]] = field(default_factory=list)
    deleted_files: list[str] = field(default_factory=list)
    changed_files: list[str] = field(default_factory=list)
    imports_removed: list[dict[str, Any]] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        return {
            "removed": [c.id for c in self.removed],
            "skipped": [{"id": c.id, "symbol": c.symbol, "why": why} for c, why in self.skipped],
            "deleted_files": self.deleted_files,
            "changed_files": self.changed_files,
            "imports_removed": self.imports_removed,
        }


def _line_start(text: bytes, pos: int) -> int:
    return text.rfind(b"\n", 0, pos) + 1


def _line_end(text: bytes, pos: int) -> int:
    """Index just past the newline that ends the line containing ``pos``."""
    nl = text.find(b"\n", pos)
    return len(text) if nl == -1 else nl + 1


def _indent(line: bytes) -> int:
    return len(line) - len(line.lstrip(b" \t"))


CLOSERS = (b"}", b")", b"]", b"?>", b"</script>")


def whole_lines(text: bytes, start: int, end: int) -> tuple[int, int, bool]:
    """A declaration's span grown to whole lines and its comment/decorator block.
    The flag says whether it covers whole lines (only then are blank lines tidied)."""
    ls = _line_start(text, start)
    if text[ls:start].strip() != b"":
        return start, end, False
    start = ls
    # Comment, docblock, decorator and attribute lines directly above.
    while start > 0:
        prev = _line_start(text, start - 1)
        line = text[prev : start - 1].strip()
        if line and line.startswith(COMMENT_STARTS) and not line.startswith(b"#!"):
            start = prev
        else:
            break
    le = _line_end(text, end) if end < len(text) else len(text)
    if text[end:le].strip() not in (b"", b";", b","):
        return start, end, False
    return start, le, True


def tidy(text: bytes, start: int, end: int) -> tuple[int, int]:
    """Tidy the blank lines around a whole-line removal: the code that's left keeps as
    many blank lines as the larger of the two gaps had, and none before a closing
    brace, the end of a block, or the end of the file."""
    decl_indent = _indent(text[start:_line_end(text, start)])

    # Blank lines just before and just after.
    before: list[int] = []  # line starts, nearest first
    pos = start
    while pos > 0:
        prev = _line_start(text, pos - 1)
        if text[prev:pos].strip() != b"":
            break
        before.append(prev)
        pos = prev
    after_end = end
    n_after = 0
    while after_end < len(text):
        nxt = _line_end(text, after_end)
        if text[after_end:nxt].strip() != b"":
            break
        after_end = nxt
        n_after += 1
    next_line = text[after_end:_line_end(text, after_end)] if after_end < len(text) else b""
    block_ends = (
        not next_line.strip()
        or next_line.strip().startswith(CLOSERS)
        or _indent(next_line) < decl_indent
    )
    if block_ends and before:
        # Nothing follows in this block: drop the blank lines that separated it from what's above.
        start = before[-1]
        if not next_line.strip():
            end = after_end  # and trailing blank lines at the end of the file
    else:
        # Between two pieces of code: keep max(before, after) blank lines, not their sum.
        for _ in range(min(len(before), n_after)):
            end = _line_end(text, end)
    return start, end


def expand(text: bytes, start: int, end: int) -> tuple[int, int]:
    s, e, whole = whole_lines(text, start, end)
    return tidy(text, s, e) if whole else (s, e)


def plan_ranges(text: bytes, spans: list[tuple[int, int]]) -> list[tuple[int, int]]:
    """Whole-line ranges for several removals in one file. Removals separated only by
    blank lines are merged before tidying, so back-to-back members leave no gap."""
    grown = sorted(whole_lines(text, s, e) for s, e in spans)
    merged: list[list] = []
    for s, e, whole in grown:
        if merged and merged[-1][2] and whole and text[merged[-1][1] : s].strip() == b"":
            merged[-1][1] = max(merged[-1][1], e)
        else:
            merged.append([s, e, whole])
    return [tidy(text, s, e) if whole else (s, e) for s, e, whole in merged]


def _merge(ranges: list[tuple[int, int]]) -> list[tuple[int, int]]:
    out: list[tuple[int, int]] = []
    for s, e in sorted(ranges):
        if out and s <= out[-1][1]:
            out[-1] = (out[-1][0], max(out[-1][1], e))
        else:
            out.append((s, e))
    return out


def _delete(text: bytes, ranges: list[tuple[int, int]]) -> bytes:
    for s, e in reversed(_merge(ranges)):
        text = text[:s] + text[e:]
    return text


def is_subsequence(new: bytes, old: bytes) -> bool:
    it = iter(old)
    return all(b in it for b in new)


def check_deletion_only(old: bytes, new: bytes) -> None:
    """Refuse anything but deletions: the new text must be a subsequence of the old."""
    if len(new) > len(old) or not is_subsequence(new, old):
        raise EditRefused("the edit would add or change text, not only delete it")


def _unused_imports(checkout: Path, files: list[str]) -> dict[tuple[str, int], dict[str, Any]]:
    files = [f for f in files if (checkout / f).is_file()]
    if not files:
        return {}
    out = subprocess.run(
        [engine.binary(), "unused-imports", str(checkout), *files],
        capture_output=True,
        text=True,
        timeout=600,
    )
    if out.returncode != 0:
        return {}
    data = json.loads(out.stdout)
    return {(u["file"], u["line"]): u for u in data.get("unused_imports") or []}


def apply(checkout: Path, candidates: list[Candidate]) -> EditResult:
    """Remove ``candidates`` from ``checkout``. Every edit is checked to be a pure deletion."""
    result = EditResult()
    by_file: dict[str, list[Candidate]] = {}
    for c in candidates:
        by_file.setdefault(c.file, []).append(c)
    edited = [f for f, cs in by_file.items() if not any(c.kind == "file" for c in cs)]
    imports_before = _unused_imports(checkout, edited)

    for rel, cs in sorted(by_file.items()):
        path = checkout / rel
        if not path.is_file():
            result.skipped.extend((c, "the file isn't in the checkout") for c in cs)
            continue
        if any(c.kind == "file" for c in cs):
            path.unlink()
            result.deleted_files.append(rel)
            result.removed.extend(cs)
            continue
        old = path.read_bytes()
        ranges: list[tuple[int, int]] = []
        spans: list[tuple[int, int]] = []
        for c in cs:
            if c.details.get("removal") == "export_keyword":
                s, e = c.details["export_keyword_span"]
                if not old[s:e].startswith(b"export"):
                    result.skipped.append((c, "the `export` keyword isn't where the engine said"))
                    continue
                ranges.append((s, e))
            else:
                spans.append((int(c.details["start_byte"]), int(c.details["end_byte"])))
            result.removed.append(c)
        new = _delete(old, ranges + plan_ranges(old, spans))
        check_deletion_only(old, new)
        path.write_bytes(new)
        result.changed_files.append(rel)

    # Imports only the removed code used.
    imports_after = _unused_imports(checkout, result.changed_files)
    newly = {k: v for k, v in imports_after.items() if k not in imports_before}
    by_import_file: dict[str, list[dict[str, Any]]] = {}
    for u in newly.values():
        by_import_file.setdefault(u["file"], []).append(u)
    for rel, us in by_import_file.items():
        path = checkout / rel
        old = path.read_bytes()
        new = _delete(old, plan_ranges(old, [(u["start_byte"], u["end_byte"]) for u in us]))
        check_deletion_only(old, new)
        path.write_bytes(new)
        result.imports_removed.extend({"file": rel, "line": u["line"], "names": u["bindings"]} for u in us)
    return result
