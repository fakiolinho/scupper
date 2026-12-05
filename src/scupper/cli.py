"""The ``scupper`` command line.

scupper scan PATH        find dead-code candidates and how sure we are (tiers A/B/C)
scupper report PATH      the same, as a Markdown (or JSON) report for review
scupper replay RUN_ID    re-show a recorded scan offline (no detectors run)
scupper doctor           check the runtimes and tools Scupper needs
"""

from __future__ import annotations

import argparse
import asyncio
import json
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

import jackline as jl

from . import __version__
from .candidates import KINDS
from .config import ConfigError
from .report import render as render_report
from .sandbox import docker_available
from .scan import DETECTORS, ScanFailed, ScanResult, replay, scan
from .tiers import TIERS
from .toolchain import ToolchainError, default_journal

LANG_NAMES = {"ts": "TS/JS", "php": "PHP", "py": "Python"}


def _stack_line(result: ScanResult) -> str:
    if result.engine.get("languages"):
        frameworks = ", ".join(result.engine.get("frameworks") or []) or "no framework detected"
        langs = ", ".join(
            f"{LANG_NAMES.get(k, k)} ({v['files']} files, {v['lines']:,} lines)"
            for k, v in result.engine["languages"].items()
        )
        return f"{langs}; {frameworks}"
    s = result.stack
    langs = []
    if s.ts:
        langs.append("TS/JS (" + ", ".join(s.ts.frameworks or ["no framework"]) + ")")
    if s.php:
        fw = ", ".join(f"{f} {s.php.laravel_major}" if f == "laravel" else f for f in s.php.frameworks)
        langs.append("PHP (" + (fw or "no framework") + ")")
    return "; ".join(langs) or "nothing to scan"


def _render(result: ScanResult, limit: int, kinds: set[str] | None, tiers: set[str] | None) -> None:
    print(f"Scanned {result.root}")
    print(f"  stack: {_stack_line(result)}")
    print(f"  found by: {'Scupper engine' if result.detectors == 'engine' else result.detectors}")
    print(f"  run:   {result.run_id}  ({result.seconds:.1f}s; replay with `scupper replay {result.run_id}`)")
    for w in result.warnings:
        print(f"  ⚠ {w}")
    for e in result.errors:
        print(f"  ✖ {e}")

    shown = [
        c
        for c in result.candidates
        if (kinds is None or c.kind in kinds) and (tiers is None or result.tier(c) in tiers)
    ]
    filtered = kinds is not None or tiers is not None
    counts = Counter((c.kind, result.tier(c)) for c in shown)
    print(f"\n{len(shown)} candidates" + (f" (of {len(result.candidates)})" if filtered else ""))
    print(f"  {'':<15} " + " ".join(f"{t:>5}" for t in TIERS))
    for kind in KINDS:
        if any(counts[(kind, t)] for t in TIERS):
            print(f"  {kind:<15} " + " ".join(f"{counts[(kind, t)]:>5}" for t in TIERS))
    print(f"  {'all':<15} " + " ".join(f"{sum(counts[(k, t)] for k in KINDS):>5}" for t in TIERS))
    print("  A = no references found, B = one question first, C = keep")
    for detector, counts_by_type in result.skipped.items():
        if counts_by_type:
            other = ", ".join(f"{k} {v}" for k, v in sorted(counts_by_type.items(), key=lambda kv: -kv[1]))
            print(f"  not dead code, from {detector}: {other}")

    if not shown or limit == 0:
        return
    print()
    for c in shown[:limit]:
        where = f"{c.file}:{c.line}" if c.line else c.file
        a = result.assessments.get(c.id)
        print(f"  {result.tier(c)}  {c.id}  {c.kind:<14} {c.symbol}")
        if c.kind != "file":
            print(f"     {'':12}  {'':<14} at {where}")
        if a and a.reasons:
            print(f"     {'':12}  {'':<14} {a.reasons[0]}")
    if len(shown) > limit:
        print(
            f"  … {len(shown) - limit} more (use --limit 0 for counts only, --json or `scupper report` for all)"
        )


def cmd_scan(args: argparse.Namespace) -> int:
    result = asyncio.run(scan(args.path, args.journal, args.detectors))
    _emit(result, args)
    return 1 if result.errors and not result.candidates else 0


def cmd_replay(args: argparse.Namespace) -> int:
    result = asyncio.run(replay(args.run_id, args.journal))
    _emit(result, args)
    return 0


def _emit(result: ScanResult, args: argparse.Namespace) -> None:
    kinds = set(args.kind) if args.kind else None
    tiers = set(args.tier) if args.tier else None
    if args.json:
        data = result.to_dict()
        data["candidates"] = [
            c
            for c in data["candidates"]
            if (kinds is None or c["kind"] in kinds) and (tiers is None or c["tier"] in tiers)
        ]
        print(json.dumps(data, indent=2, ensure_ascii=False))
    else:
        _render(result, args.limit, kinds, tiers)


def cmd_report(args: argparse.Namespace) -> int:
    if args.run:
        result = asyncio.run(replay(args.run, args.journal))
    else:
        result = asyncio.run(scan(args.path, args.journal, args.detectors))
    text = (
        json.dumps(result.to_dict(), indent=2, ensure_ascii=False)
        if args.format == "json"
        else render_report(result)
    )
    if args.out:
        Path(args.out).write_text(text + "\n")
        a, b, c = (len(result.in_tier(t)) for t in TIERS)
        print(f"Wrote {args.out}: {a} tier A, {b} tier B, {c} tier C (scan {result.run_id})")
    else:
        print(text)
    return 0


def _version(cmd: list[str]) -> str | None:
    if shutil.which(cmd[0]) is None:
        return None
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return (out.stdout or out.stderr).strip().splitlines()[0] if out.returncode == 0 else None


def cmd_doctor(args: argparse.Namespace) -> int:
    checks = {
        "node": _version(["node", "--version"]),
        "npx": _version(["npx", "--version"]),
        "php": _version(["php", "--version"]),
        "composer": _version(["composer", "--version", "--no-ansi"]),
        "docker": "running" if docker_available() else None,
        "jackline": getattr(jl, "__version__", "installed"),
    }
    for name, version in checks.items():
        print(f"  {'✔' if version else '✖'} {name:<9} {version or 'missing'}")
    print(f"  journal   {args.journal}")
    required_missing = [n for n in ("node", "npx", "php", "composer") if not checks[n]]
    if required_missing:
        print(
            f"\nMissing: {', '.join(required_missing)}. "
            "TS/JS scans need node; PHP scans need php and composer."
        )
    return 0


def _detectors_arg(p: argparse.ArgumentParser) -> None:
    p.add_argument(
        "--detectors",
        choices=DETECTORS,
        default="engine",
        help="engine: Scupper's own analysis (default); legacy: knip and PHPStan+shipmonk; both",
    )


def _key(c) -> tuple[str, str]:
    """Comparable identity across detectors: knip/shipmonk and the engine name things slightly differently."""
    kind = {
        "type": "export",
        "enum_member": "member",
        "property": "member",
        "constant": "member",
        "method": "member",
    }
    symbol = c.symbol.replace("::$", "::")
    return (kind.get(c.kind, c.kind), symbol)


def cmd_compare(args: argparse.Namespace) -> int:
    result = asyncio.run(scan(args.path, args.journal, "both"))
    langs = {c.language for c in result.candidates if c.detector != "scupper"}
    engine = {_key(c): c for c in result.candidates if c.detector == "scupper" and c.language in langs}
    legacy = {_key(c): c for c in result.candidates if c.detector != "scupper"}
    only_engine = sorted(set(engine) - set(legacy))
    only_legacy = sorted(set(legacy) - set(engine))
    both = set(engine) & set(legacy)
    if args.json:
        print(
            json.dumps(
                {
                    "run_id": result.run_id,
                    "both": len(both),
                    "only_engine": [engine[k].to_dict() for k in only_engine],
                    "only_legacy": [legacy[k].to_dict() for k in only_legacy],
                },
                indent=2,
                ensure_ascii=False,
            )
        )
        return 0
    print(
        f"Compared on {result.root} (scan {result.run_id}), languages: {', '.join(sorted(langs)) or 'none'}"
    )
    print(f"  both report:        {len(both)}")
    print(f"  only the engine:    {len(only_engine)}")
    print(f"  only knip/shipmonk: {len(only_legacy)}")
    for title, keys, table in (
        ("Only the engine", only_engine, engine),
        ("Only knip/shipmonk", only_legacy, legacy),
    ):
        if keys:
            print(f"\n{title}:")
            for k in keys:
                c = table[k]
                tier = result.tier(c)
                print(f"  {tier}  {c.kind:<12} {c.symbol}")
    return 0


def cmd_fix(args: argparse.Namespace) -> int:
    from .fix import fix

    result = asyncio.run(
        fix(
            args.path,
            args.journal,
            verify_changes=not args.no_verify,
            branches=args.branches,
            only=args.only,
            max_files=args.max_files,
        )
    )
    if args.json:
        print(json.dumps(result.to_dict(), indent=2, ensure_ascii=False, default=str))
        return 0
    print(f"Fixed {result.scan.root} at {result.head[:10]} (run {result.run_id}, {result.seconds:.0f}s)")
    print(f"  work: {result.workdir}")
    print(f"  scan: {result.scan.run_id}: {len(result.scan.in_tier('A'))} tier A candidates")
    for lang, base in result.baselines.items():
        checks = (
            ", ".join(f"{k} {'ok' if v else 'FAILS'}" for k, v in base.get("checks", {}).items()) or "none"
        )
        print(f"  baseline {lang}: install {'ok' if base.get('install_ok') else 'FAILS'}; {checks}")
    print()
    if not result.sets:
        print("No change sets: nothing in tier A that the editor can remove.")
    for s in result.sets:
        edit = s.get("edit") or {}
        stat = edit.get("shortstat") or ""
        print(f"  {s['name']:<32} {s['status']}")
        if stat:
            print(f"  {'':<32} {stat}")
        if edit.get("patch"):
            print(f"  {'':<32} {edit['patch']}")
        if s.get("branch"):
            print(f"  {'':<32} branch {s['branch']['branch']}")
    if result.skipped:
        reasons = Counter(s["why"] for s in result.skipped)
        print(f"\nNot removed automatically ({len(result.skipped)}):")
        for why, n in reasons.most_common():
            print(f"  {n} × {why}")
    failed = [s for s in result.sets if str(s.get("status", "")).startswith("failed")]
    return 1 if failed and not any(s.get("status") == "verified" for s in result.sets) else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="scupper", description="Find dead code, and remove it with proof.")
    parser.add_argument("--version", action="version", version=f"scupper {__version__}")
    parser.add_argument("--journal", default=None, help="Jackline journal (default: ~/.scupper/journal.db)")
    sub = parser.add_subparsers(dest="command", required=True)

    for name, fn, helptext in (
        ("scan", cmd_scan, "find dead-code candidates in a repository"),
        ("replay", cmd_replay, "re-show a recorded scan without running detectors"),
    ):
        p = sub.add_parser(name, help=helptext)
        if name == "scan":
            p.add_argument("path", nargs="?", default=".")
            _detectors_arg(p)
        else:
            p.add_argument("run_id")
        p.add_argument("--json", action="store_true", help="machine-readable output")
        p.add_argument(
            "--limit", type=int, default=25, help="candidates to list (default 25; 0 = counts only)"
        )
        p.add_argument("--kind", action="append", choices=KINDS, help="only this kind (repeatable)")
        p.add_argument("--tier", action="append", choices=TIERS, help="only this tier (repeatable)")
        p.set_defaults(fn=fn)
    p = sub.add_parser("report", help="a Markdown or JSON report of a scan")
    p.add_argument("path", nargs="?", default=".")
    p.add_argument("--run", help="report on a recorded scan instead of scanning again")
    p.add_argument("--format", choices=("md", "json"), default="md")
    p.add_argument("--out", help="write to this file instead of stdout")
    _detectors_arg(p)
    p.set_defaults(fn=cmd_report)
    p = sub.add_parser("compare", help="engine vs. knip/shipmonk on one repository (for engine development)")
    p.add_argument("path", nargs="?", default=".")
    p.add_argument("--json", action="store_true", help="machine-readable output")
    p.set_defaults(fn=cmd_compare)
    p = sub.add_parser("fix", help="remove tier A dead code: verified change sets, as patches (or branches)")
    p.add_argument("path", nargs="?", default=".")
    p.add_argument("--no-verify", action="store_true", help="skip the Docker build/test verification")
    p.add_argument("--branches", action="store_true", help="push each verified set to a scupper/<set> branch")
    p.add_argument("--only", action="append", help="only this change set (repeatable)")
    p.add_argument("--max-files", type=int, default=15, help="files per change set (default 15)")
    p.add_argument("--json", action="store_true", help="machine-readable output")
    p.set_defaults(fn=cmd_fix)
    sub.add_parser("doctor", help="check runtimes and tools").set_defaults(fn=cmd_doctor)

    args = parser.parse_args(argv)
    if args.journal is None:
        args.journal = str(default_journal())
    elif (args.command == "replay" or getattr(args, "run", None)) and not Path(args.journal).is_file():
        print(f"error: no journal at {args.journal}", file=sys.stderr)
        return 2
    try:
        return args.fn(args)
    except (ToolchainError, ConfigError, ScanFailed, jl.JacklineError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
