"""Evidence: what Scupper checks about each candidate beyond the detector's word.

``gather`` is deterministic and read-only. It runs as one Jackline tool, so
the evidence behind every tier is journaled and replays exactly.
"""

from __future__ import annotations

import re
import time
from typing import Any

from ..candidates import Candidate
from ..config import Config
from . import laravel, vendor
from .history import GitHistory
from .textsearch import TextIndex, patterns_for


def gather(
    root: str, candidates: list[Candidate], config: Config, laravel_app: bool
) -> dict[str, dict[str, Any]]:
    """Evidence per candidate ID."""
    index = TextIndex(root)
    history = GitHistory(root)
    routes = laravel.route_usages(root) if laravel_app else {}
    now = time.time()
    php_members = {
        c.symbol.rsplit("::", 1)[-1].lstrip("$"): c.kind
        for c in candidates
        if c.language == "php" and "::" in c.symbol
    }
    from_vendor = vendor.references(root, php_members)
    # References from code that is itself dead don't keep anything alive (SCARF's rule).
    dead_files = {c.file for c in candidates if c.kind == "file"}
    out: dict[str, dict[str, Any]] = {}
    for c in candidates:
        ev: dict[str, Any] = {}

        keep = config.kept_by(c.symbol, c.file)
        if keep:
            ev["keep"] = f"scupper.toml keep pattern `{keep}`"
        elif c.line and any(config.keep_marker in line for line in index.comment_above(c.file, c.line)):
            ev["keep"] = f"`{config.keep_marker}` comment"

        spec = patterns_for(c.kind, c.language, c.symbol, c.file, c.details)
        if spec is not None:
            pattern, prefilter = spec
            # References from the candidate's own file don't count: the detector
            # already analysed those (for dependencies, it's the manifest itself).
            hits, total = index.search(re.compile(pattern), prefilter, exclude={c.file} | dead_files)
            if c.language == "php" and c.kind == "property":
                # Public properties of mailables, notifications and components
                # become Blade variables: `$name` in a view.
                name = c.symbol.rsplit("::", 1)[-1].lstrip("$")
                more, n = index.search(
                    re.compile(rf"\${re.escape(name)}(?!\w)"),
                    [name],
                    suffix=".blade.php",
                    limit=5 - len(hits),
                )
                hits, total = hits + more, total + n
            ev["text_refs"] = [h.to_dict() for h in hits]
            ev["text_ref_count"] = total

        member = c.symbol.rsplit("::", 1)[-1].lstrip("$")
        if c.language == "php" and "::" in c.symbol and (refs := from_vendor.get(member)):
            ev["vendor_refs"] = refs

        if laravel_app and c.language == "php" and (why := laravel.convention(c.kind, c.symbol)):
            ev["framework_convention"] = why

        if c.language == "php" and c.kind == "method":
            if where := laravel.routed(c.symbol, routes):
                ev["routes"] = where[:5]
            decl = index.line(c.file, c.line) if c.line else None
            if decl is not None:
                ev["declaration"] = decl.strip()[:200]
            ev["in_interface"] = _is_interface(index, c)
            body = "\n".join(index.lines_after(c.file, c.line, 8)) if c.line else ""
            if laravel_app and _RELATION.search(body):
                ev["eloquent_relation"] = True

        age = history.of_file(c.file) if c.kind == "file" or not c.line else history.of_line(c.file, c.line)
        ev["age"] = age.to_dict(now)
        if not history.available:
            ev["age"]["no_git"] = True
        out[c.id] = ev
    return out


_RELATION = re.compile(
    r"return\s+\$this->(?:belongsTo|hasMany|hasOne|belongsToMany|morphTo|morphMany|morphOne|morphToMany"
    r"|morphedByMany|hasManyThrough|hasOneThrough)\s*\("
)


def _is_interface(index: TextIndex, c: Candidate) -> bool:
    cls = c.symbol.rsplit("::", 1)[0].rsplit("\\", 1)[-1]
    for rel, text in index.files:
        if rel == c.file:
            return re.search(rf"\binterface\s+{re.escape(cls)}\b", text) is not None
    return False
