"""``scupper report``: a Markdown report of a scan, for people to review."""

from __future__ import annotations

import time
from collections import Counter, defaultdict
from typing import Any

from .candidates import KINDS, Candidate
from .scan import ScanResult
from .tiers import TIERS

TIER_TITLES = {
    "A": "Tier A: no references found, safe to plan",
    "B": "Tier B: probably dead, one question first",
    "C": "Tier C: keep",
}


def _where(c: Candidate) -> str:
    return f"`{c.file}:{c.line}`" if c.line else f"`{c.file}`"


def _name(c: Candidate) -> str:
    if c.kind == "file":
        return f"`{c.file}`"
    if c.language == "ts" and "#" in c.symbol:
        return f"`{c.symbol.split('#', 1)[1]}`"
    if c.language == "php" and "::" in c.symbol:
        return f"`{c.symbol.rsplit(chr(92), 1)[-1]}`"
    return f"`{c.symbol}`"


def _age(ev: dict[str, Any]) -> str:
    age = ev.get("age") or {}
    if age.get("uncommitted"):
        return "uncommitted"
    days = age.get("age_days")
    if days is None:
        return "—"
    if days >= 365:
        return f"{days / 365:.1f} y"
    return f"{days} d"


def _esc(text: str) -> str:
    return text.replace("|", "\\|").replace("\n", " ")


def render(result: ScanResult) -> str:
    out: list[str] = []
    s = result.stack
    stack = []
    if s.ts:
        stack.append("TS/JS (" + ", ".join(s.ts.frameworks or ["no framework"]) + ")")
    if s.php:
        fw = ", ".join(f"{f} {s.php.laravel_major}" if f == "laravel" else f for f in s.php.frameworks)
        stack.append("PHP (" + (fw or "no framework") + ")")

    out.append(f"# Dead code report: {result.root.rsplit('/', 1)[-1]}")
    out.append("")
    out.append(f"- **Repository:** `{result.root}`")
    out.append(f"- **Stack:** {'; '.join(stack) or 'nothing to scan'}")
    out.append(f"- **Scan:** `{result.run_id}` (replay with `scupper replay {result.run_id}`)")
    out.append(f"- **Generated:** {time.strftime('%Y-%m-%d %H:%M')}")
    out.append(
        f"- **Rules:** code changed in the last {result.config.min_age_days} days is never tier A"
        + (
            f"; keep patterns: {', '.join(f'`{k}`' for k in result.config.keep)}"
            if result.config.keep
            else ""
        )
    )
    for e in result.errors:
        out.append(f"- **Error:** {_esc(e)}")
    for w in result.warnings:
        out.append(f"- **Warning:** {_esc(w)}")
    out.append("")

    # Summary
    kinds = [k for k in KINDS if any(c.kind == k for c in result.candidates)]
    counts = Counter((result.tier(c), c.kind) for c in result.candidates)
    out.append("## Summary")
    out.append("")
    out.append("| Kind | " + " | ".join(f"Tier {t}" for t in TIERS) + " | Total |")
    out.append("|---|" + "---:|" * (len(TIERS) + 1))
    for k in kinds:
        row = [counts[(t, k)] for t in TIERS]
        out.append(f"| {k} | " + " | ".join(str(n) for n in row) + f" | {sum(row)} |")
    totals = [len(result.in_tier(t)) for t in TIERS]
    out.append("| **all** | " + " | ".join(f"**{n}**" for n in totals) + f" | **{sum(totals)}** |")
    out.append("")
    out.append(
        "A candidate is what a detector reported. The tier says how sure Scupper is after checking text "
        "references in other files, framework wiring (such as Laravel routes), git history and keep rules. "
        "Nothing has been changed."
    )
    out.append("")

    # Tier A: grouped by file
    a = result.in_tier("A")
    out.append(f"## {TIER_TITLES['A']} ({len(a)})")
    out.append("")
    if a:
        by_file: dict[str, list[Candidate]] = defaultdict(list)
        for c in a:
            by_file[c.file].append(c)
        out.append("| Where | Kind | What | Last changed | Detector says |")
        out.append("|---|---|---|---|---|")
        for file in sorted(by_file):
            for c in by_file[file]:
                ev = result.evidence.get(c.id, {})
                out.append(f"| {_where(c)} | {c.kind} | {_name(c)} | {_age(ev)} | {_esc(c.reason)} |")
    else:
        out.append("None.")
    out.append("")

    # Tier B: with the question
    b = result.in_tier("B")
    out.append(f"## {TIER_TITLES['B']} ({len(b)})")
    out.append("")
    if b:
        out.append("| Where | Kind | What | Last changed | Question |")
        out.append("|---|---|---|---|---|")
        for c in b:
            reasons = "; ".join(result.assessments[c.id].reasons)
            ev = result.evidence.get(c.id, {})
            out.append(f"| {_where(c)} | {c.kind} | {_name(c)} | {_age(ev)} | {_esc(reasons)} |")
    else:
        out.append("None.")
    out.append("")

    # Tier C: why, then the list folded
    cs = result.in_tier("C")
    out.append(f"## {TIER_TITLES['C']} ({len(cs)})")
    out.append("")
    if cs:
        why = Counter(
            _reason_kind(result.assessments[c.id].reasons[0]) for c in cs if c.id in result.assessments
        )
        for reason, n in why.most_common():
            out.append(f"- {n} × {reason}")
        out.append("")
        out.append("<details><summary>All tier C candidates</summary>")
        out.append("")
        out.append("| Where | Kind | What | Why kept |")
        out.append("|---|---|---|---|")
        for c in cs:
            reason = result.assessments[c.id].reasons[0] if c.id in result.assessments else ""
            out.append(f"| {_where(c)} | {c.kind} | {_name(c)} | {_esc(reason)} |")
        out.append("")
        out.append("</details>")
    else:
        out.append("None.")
    out.append("")
    return "\n".join(out)


def _reason_kind(reason: str) -> str:
    if reason.startswith("named in"):
        return "named in other files (text reference)"
    if reason.startswith("used by a route"):
        return "used by a Laravel route"
    if reason.startswith("kept by"):
        return "kept by configuration"
    if reason.startswith("an installed package"):
        return "an installed package uses it by name (framework hook or package option)"
    if reason.startswith("framework convention"):
        return "framework convention (Laravel calls it by name)"
    return reason
