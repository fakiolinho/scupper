"""The ``scupper`` command line.

scupper scan PATH        find dead-code candidates in a repository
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
from .sandbox import docker_available
from .scan import ScanResult, replay, scan
from .toolchain import ToolchainError, default_journal


def _render(result: ScanResult, limit: int, kinds: set[str] | None) -> None:
    s = result.stack
    langs = []
    if s.ts:
        langs.append("TS/JS (" + ", ".join(s.ts.frameworks or ["no framework"]) + ")")
    if s.php:
        fw = ", ".join(f"{f} {s.php.laravel_major}" if f == "laravel" else f for f in s.php.frameworks)
        langs.append("PHP (" + (fw or "no framework") + ")")
    print(f"Scanned {result.root}")
    print(f"  stack: {'; '.join(langs) or 'nothing to scan'}")
    print(f"  run:   {result.run_id}  ({result.seconds:.1f}s; replay with `scupper replay {result.run_id}`)")
    for w in result.warnings:
        print(f"  ⚠ {w}")
    for e in result.errors:
        print(f"  ✖ {e}")

    shown = [c for c in result.candidates if kinds is None or c.kind in kinds]
    counts = Counter(c.kind for c in shown)
    print(f"\n{len(shown)} candidates" + (f" (of {len(result.candidates)})" if kinds else ""))
    for kind in KINDS:
        if counts[kind]:
            print(f"  {kind:<15} {counts[kind]:>5}")
    for detector, counts_by_type in result.skipped.items():
        if counts_by_type:
            other = ", ".join(f"{k} {v}" for k, v in sorted(counts_by_type.items(), key=lambda kv: -kv[1]))
            print(f"  not dead code, from {detector}: {other}")

    if not shown or limit == 0:
        return
    print()
    for c in shown[:limit]:
        where = f"{c.file}:{c.line}" if c.line else c.file
        print(f"  {c.id}  {c.kind:<14} {c.symbol}")
        if c.kind != "file":
            print(f"  {'':12}  {'':<14} at {where}")
    if len(shown) > limit:
        print(f"  … {len(shown) - limit} more (use --limit 0 for counts only, --json for everything)")


def cmd_scan(args: argparse.Namespace) -> int:
    result = asyncio.run(scan(args.path, args.journal))
    _emit(result, args)
    return 1 if result.errors and not result.candidates else 0


def cmd_replay(args: argparse.Namespace) -> int:
    result = asyncio.run(replay(args.run_id, args.journal))
    _emit(result, args)
    return 0


def _emit(result: ScanResult, args: argparse.Namespace) -> None:
    kinds = set(args.kind) if args.kind else None
    if args.json:
        data = result.to_dict()
        if kinds:
            data["candidates"] = [c for c in data["candidates"] if c["kind"] in kinds]
        print(json.dumps(data, indent=2, ensure_ascii=False))
    else:
        _render(result, args.limit, kinds)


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
        else:
            p.add_argument("run_id")
        p.add_argument("--json", action="store_true", help="machine-readable output")
        p.add_argument(
            "--limit", type=int, default=25, help="candidates to list (default 25; 0 = counts only)"
        )
        p.add_argument("--kind", action="append", choices=KINDS, help="only this kind (repeatable)")
        p.set_defaults(fn=fn)
    sub.add_parser("doctor", help="check runtimes and tools").set_defaults(fn=cmd_doctor)

    args = parser.parse_args(argv)
    if args.journal is None:
        args.journal = str(default_journal())
    elif args.command == "replay" and not Path(args.journal).is_file():
        print(f"error: no journal at {args.journal}", file=sys.stderr)
        return 2
    try:
        return args.fn(args)
    except (ToolchainError, jl.JacklineError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
