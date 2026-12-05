"""``scupper fix``: remove tier A dead code, one verified change set at a time.

Everything happens in private clones under ``~/.scupper/fixes/<run>/``, never in
your working tree:

1. clone the repository at HEAD, scan the clone (engine, evidence, tiers);
2. group tier A candidates into change sets (by language and area, size-capped);
3. per set: clone, delete (deletion-only, checked), remove the imports the
   deletion orphaned, commit, write a patch;
4. re-run the engine on the result: what was removed must be gone, and no new
   parse errors may appear;
5. verify in Docker against a baseline of the unmodified code (install,
   typecheck, build, tests); a failing set is split in half once to save
   the parts that pass;
6. with ``--branches``, push each passing set to a ``scupper/<set>`` branch of
   your repository. That's the only write to it.

The whole run is a Jackline run: the tools are scoped (the editor can only
delete), budgeted, and journaled, so ``scupper replay`` shows what happened.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import jackline as jl

from ..adapters import engine
from ..candidates import Candidate
from ..scan import ScanResult, scan
from ..toolchain import home
from . import edit, plan, verify

FIX_BUDGET = jl.Budget(minutes=360, steps=400)


def _git(cwd: Path, *args: str, check: bool = True) -> str:
    out = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    if check and out.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {out.stderr.strip()}")
    return out.stdout.strip()


def _clone(source: Path, dest: Path, link_from: Path | None = None) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        ["git", "clone", "--quiet", "--shared", str(source), str(dest)], check=True, capture_output=True
    )
    # The engine's evidence reads installed packages; link them (read-only use) instead of installing.
    for d in ("node_modules", "vendor"):
        src = (link_from or source) / d
        if src.is_dir() and not (dest / d).exists():
            (dest / d).symlink_to(src.resolve(), target_is_directory=True)


# ---------------------------------------------------------------- tools


@jl.tool(effect="idempotent", output=jl.trusted())
def apply_change_set(base: str, workdir: str, name: str, candidates: list, origin: str) -> dict:
    """Clone the base checkout and delete this change set's candidates from it (deletion-only)."""
    dest = Path(workdir) / "sets" / name
    _clone(Path(base), dest, link_from=Path(origin))
    cands = [Candidate.from_dict(c) for c in candidates]
    result = edit.apply(dest, cands)
    if not result.removed:
        return {"name": name, "applied": False, **result.to_dict()}
    _git(dest, "add", "-A")
    lines = [f"Remove {len(result.removed)} unused item(s) ({name})", ""]
    lines += [f"- {c.kind} {c.symbol}" for c in result.removed]
    if result.imports_removed:
        lines += ["", f"Also removes {len(result.imports_removed)} import(s) only the removed code used."]
    lines += ["", "Found and removed by Scupper (deletion-only, verified against a baseline)."]
    _git(
        dest,
        "-c",
        "user.name=Scupper",
        "-c",
        "user.email=scupper@localhost",
        "commit",
        "-q",
        "-m",
        "\n".join(lines),
    )
    patch_dir = Path(workdir) / "patches"
    patch_dir.mkdir(parents=True, exist_ok=True)
    patch = patch_dir / f"{name}.patch"
    patch.write_text(_git(dest, "format-patch", "-1", "--stdout") + "\n")
    stat = _git(dest, "diff", "--shortstat", "HEAD~1", "HEAD")
    return {
        "name": name,
        "applied": True,
        "checkout": str(dest),
        "commit": _git(dest, "rev-parse", "HEAD"),
        "patch": str(patch),
        "shortstat": stat,
        **result.to_dict(),
    }


@jl.tool(effect="read_only", output=jl.trusted())
def engine_recheck(checkout: str, removed: list, base_parse_errors: int) -> dict:
    """Run the engine on the edited checkout: removed items must be gone, no new parse errors."""
    raw = engine.run_engine(checkout)
    symbols = {(c["kind"], c["symbol"]) for c in raw.get("candidates") or []}
    still = [r for r in removed if (r["kind"], r["symbol"]) in symbols and r["kind"] != "file"]
    parse_errors = sum(
        v.get("parse_errors", 0) for v in (raw.get("stats") or {}).get("languages", {}).values()
    )
    return {
        "ok": not still and parse_errors <= base_parse_errors,
        "still_reported": still,
        "parse_errors": parse_errors,
        "candidates_after": len(raw.get("candidates") or []),
    }


@jl.tool(effect="read_only", output=jl.trusted())
def verify_checkout(checkout: str, plan_: dict) -> dict:
    """Install, typecheck, build and test a checkout in a Docker sandbox."""
    p = verify.Plan(
        plan_["language"],
        plan_["image"],
        plan_["install"],
        [verify.Check(k, v) for k, v in plan_["checks"].items()],
        env=plan_.get("env") or {},
        caches=plan_.get("caches") or {},
    )
    return verify.run(Path(checkout), p).to_dict()


def _branch_exists(args: dict, key: str):
    repo, branch = Path(args["repo"]), args["branch"]
    out = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", f"refs/heads/{branch}"],
        cwd=repo,
        capture_output=True,
        text=True,
    )
    if out.returncode == 0:
        return jl.committed({"branch": branch, "commit": out.stdout.strip()})
    return jl.not_committed()


@jl.tool(effect="irreversible", output=jl.trusted(), reconcile=_branch_exists)
def create_branch(repo: str, checkout: str, branch: str) -> dict:
    """Push a verified change set to a new branch of the repository (never to the current branch)."""
    exists = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", f"refs/heads/{branch}"], cwd=repo, capture_output=True
    )
    if exists.returncode == 0:
        raise RuntimeError(f"branch {branch} already exists in {repo}")
    _git(Path(checkout), "push", "--quiet", repo, f"HEAD:refs/heads/{branch}")
    return {"branch": branch, "commit": _git(Path(checkout), "rev-parse", "HEAD")}


TOOLS = [apply_change_set, engine_recheck, verify_checkout, create_branch]


def _plan_dict(p: verify.Plan) -> dict:
    return {**p.to_dict(), "env": p.env, "caches": p.caches}


# ---------------------------------------------------------------- the run


async def fix_agent(run: jl.Run, args: dict) -> dict:
    """Pure orchestration: every outside effect is a tool call through ``run``."""
    sets = [
        plan.ChangeSet(s["name"], s["language"], s["area"], [Candidate.from_dict(c) for c in s["candidates"]])
        for s in args["sets"]
    ]
    baselines: dict[str, dict] = {}
    plans: dict[str, dict] = {}
    results = []
    queue: list[tuple[plan.ChangeSet, int]] = [(s, 0) for s in sets]
    while queue:
        cs, depth = queue.pop(0)
        out: dict[str, Any] = {
            "name": cs.name,
            "language": cs.language,
            "depth": depth,
            "size": len(cs.candidates),
        }
        applied = run.reveal(
            await run.call(
                apply_change_set,
                base=args["base"],
                workdir=args["workdir"],
                name=cs.name,
                candidates=[c.to_dict() for c in cs.candidates],
                origin=args["origin"],
            )
        )
        out["edit"] = applied
        if not applied["applied"]:
            out["status"] = "nothing to remove"
            results.append(out)
            continue
        removed = [c.to_dict() for c in cs.candidates if c.id in set(applied["removed"])]
        recheck = run.reveal(
            await run.call(
                engine_recheck,
                checkout=applied["checkout"],
                removed=removed,
                base_parse_errors=args["parse_errors"],
            )
        )
        out["recheck"] = recheck
        status = "edited"
        if not recheck["ok"]:
            status = "failed: the engine still reports what was removed, or parse errors appeared"
        elif args["verify"]:
            problems: list[str] = []
            proven = False
            for lang in sorted({c.language for c in cs.candidates}):
                if lang not in plans:
                    found = verify.plans_for(Path(args["base"]), {lang})
                    plans[lang] = _plan_dict(found[0]) if found else {}
                if not plans[lang]:
                    continue
                if lang not in baselines:
                    baselines[lang] = run.reveal(
                        await run.call(verify_checkout, checkout=args["base"], plan_=plans[lang])
                    )
                base = verify.Outcome(**{k: v for k, v in baselines[lang].items() if k != "log_tail"})
                if not verify.comparable(base):
                    continue
                after_raw = run.reveal(
                    await run.call(verify_checkout, checkout=applied["checkout"], plan_=plans[lang])
                )
                after = verify.Outcome(**{k: v for k, v in after_raw.items() if k != "log_tail"})
                ok, why = verify.judge(base, after)
                out.setdefault("verify", {})[lang] = {"after": after_raw, "ok": ok, "problems": why}
                problems += why
                proven = True
            if problems:
                status = "failed: " + "; ".join(problems)
                if len(cs.candidates) > 1 and depth < 2:
                    half = len(cs.candidates) // 2
                    for i, part in enumerate((cs.candidates[:half], cs.candidates[half:]), 1):
                        queue.append(
                            (plan.ChangeSet(f"{cs.name}.{i}", cs.language, cs.area, part), depth + 1)
                        )
                    status += " (split in two and retried)"
            elif proven:
                status = "verified"
            else:
                status = "unverified: the baseline had no passing checks to compare against"
        out["status"] = status
        if args["branches"] and status == "verified":
            out["branch"] = run.reveal(
                await run.call(
                    create_branch,
                    repo=args["origin"],
                    checkout=applied["checkout"],
                    branch=f"scupper/{cs.name}",
                )
            )
        results.append(out)
    return {"results": results, "baselines": baselines, "plans": plans}


@dataclass
class FixResult:
    run_id: str
    scan: ScanResult
    workdir: Path
    head: str
    sets: list[dict] = field(default_factory=list)
    skipped: list[dict] = field(default_factory=list)
    baselines: dict = field(default_factory=dict)
    plans: dict = field(default_factory=dict)
    seconds: float = 0.0

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "scan_run_id": self.scan.run_id,
            "root": self.scan.root,
            "head": self.head,
            "workdir": str(self.workdir),
            "sets": self.sets,
            "skipped": self.skipped,
            "baselines": self.baselines,
            "plans": self.plans,
            "seconds": round(self.seconds, 1),
        }


async def fix(
    root: str | Path,
    journal: str | Path,
    *,
    verify_changes: bool = True,
    branches: bool = False,
    only: list[str] | None = None,
    max_files: int = plan.MAX_FILES,
) -> FixResult:
    started = time.monotonic()
    origin = Path(root).resolve()
    if not (origin / ".git").exists():
        raise RuntimeError(f"{origin} isn't a git repository: scupper fix works on commits")
    run_id = f"fix-{time.strftime('%Y%m%d-%H%M%S')}-{uuid.uuid4().hex[:6]}"
    workdir = home() / "fixes" / run_id
    base = workdir / "base"
    _clone(origin, base)
    head = _git(base, "rev-parse", "HEAD")

    # Scan the clone, so spans match exactly the code being edited.
    scanned = await scan(base, journal)
    tier_a = scanned.in_tier("A")
    removable, skipped = [], []
    for c in tier_a:
        why = plan.removable(c)
        if why:
            skipped.append({"id": c.id, "kind": c.kind, "symbol": c.symbol, "why": why})
        else:
            removable.append(c)
    sets = plan.plan(removable, max_files=max_files)
    if only:
        sets = [s for s in sets if s.name in only]
    parse_errors = sum(v.get("parse_errors", 0) for v in (scanned.engine.get("languages") or {}).values())

    args = {
        "base": str(base),
        "origin": str(origin),
        "workdir": str(workdir),
        "sets": [s.to_dict() for s in sets],
        "verify": verify_changes,
        "branches": branches,
        "parse_errors": parse_errors,
    }
    result = await jl.start(
        fix_agent, args, run_id=run_id, journal=str(journal), budget=FIX_BUDGET, grants=TOOLS
    )
    if result.status != "completed":
        raise RuntimeError(f"fix run {run_id} {result.status}: {result.error}")
    out = FixResult(
        run_id,
        scanned,
        workdir,
        head,
        result.value["results"],
        skipped,
        result.value["baselines"],
        result.value["plans"],
        time.monotonic() - started,
    )
    (workdir / "fix.json").write_text(json.dumps(out.to_dict(), indent=2, default=str))
    return out
