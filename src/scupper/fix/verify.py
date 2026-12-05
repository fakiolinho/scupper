"""Verification: install, typecheck, build and test a checkout in a Docker sandbox.

A change set is judged against a *baseline*: the same checks on the unmodified
code. It passes if every check that passed before still passes. A check that
already failed (a test needing a database, a broken build) can't count for or
against a change.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from ..sandbox import DockerSandbox, SandboxResult

MARK = "__SCUPPER_CHECK__"


@dataclass
class Check:
    name: str
    command: str


@dataclass
class Plan:
    language: str
    image: str
    install: str
    checks: list[Check] = field(default_factory=list)
    env: dict[str, str] = field(default_factory=dict)
    caches: dict[str, str] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "language": self.language,
            "image": self.image,
            "install": self.install,
            "checks": {c.name: c.command for c in self.checks},
        }


def _json(path: Path) -> dict[str, Any]:
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return {}


def _node_major(root: Path, pkg: dict[str, Any]) -> int:
    for name in (".nvmrc", ".node-version"):
        p = root / name
        if p.is_file() and (m := re.search(r"\d+", p.read_text())):
            return int(m.group())
    if m := re.search(r"\d+", str((pkg.get("engines") or {}).get("node") or "")):
        return max(int(m.group()), 18)
    return 22


def ts_plan(root: Path) -> Plan | None:
    pkg = _json(root / "package.json")
    if not pkg:
        return None
    scripts = pkg.get("scripts") or {}
    deps = {**(pkg.get("dependencies") or {}), **(pkg.get("devDependencies") or {})}
    if (root / "pnpm-lock.yaml").exists():
        install = "corepack enable >/dev/null 2>&1; pnpm install --frozen-lockfile"
        run = "pnpm run"
    elif (root / "yarn.lock").exists():
        install = "yarn install --frozen-lockfile --non-interactive"
        run = "yarn run"
    elif (root / "package-lock.json").exists():
        install = "npm ci --no-audit --no-fund"
        run = "npm run"
    else:
        install = "npm install --no-audit --no-fund"
        run = "npm run"
    checks: list[Check] = []
    for name in ("typecheck", "type-check", "check-types", "types"):
        if name in scripts:
            checks.append(Check("typecheck", f"{run} {name}"))
            break
    else:
        if (root / "tsconfig.json").exists() and "typescript" in deps and "nuxt" not in deps:
            checks.append(Check("typecheck", "npx --no-install tsc --noEmit -p ."))
    if "build" in scripts:
        checks.append(Check("build", f"{run} build"))
    test = str(scripts.get("test") or "")
    if test and "no test specified" not in test:
        checks.append(Check("test", f"{run} test"))
    major = _node_major(root, pkg)
    return Plan(
        "ts",
        f"node:{major}-bookworm",
        install,
        checks,
        env={"CI": "true", "NODE_OPTIONS": "--max-old-space-size=3072"},
        caches={"scupper-cache-npm": "/root/.npm", "scupper-cache-yarn": "/usr/local/share/.cache/yarn"},
    )


def php_plan(root: Path) -> Plan | None:
    composer = _json(root / "composer.json")
    if not composer:
        return None
    require = {**(composer.get("require") or {}), **(composer.get("require-dev") or {})}
    lint_dirs = (
        " ".join(d for d in ("app", "src", "routes", "config", "database", "tests") if (root / d).is_dir())
        or "."
    )
    checks: list[Check] = [
        Check(
            "php-lint",
            f"find {lint_dirs} -name '*.php' -not -path '*/vendor/*' -print0 | xargs -0 -n1 -P4 php -l >/dev/null",
        )
    ]
    if "laravel/framework" in require:
        checks.append(
            Check(
                "artisan",
                "cp -n .env.example .env 2>/dev/null; php artisan key:generate --force >/dev/null && "
                "php artisan route:list >/dev/null && php artisan config:cache >/dev/null",
            )
        )
    if (root / "phpunit.xml").exists() or (root / "phpunit.xml.dist").exists():
        runner = "vendor/bin/pest" if "pestphp/pest" in require else "vendor/bin/phpunit"
        checks.append(Check("test", runner))
    return Plan(
        "php",
        "composer:2",
        "composer install --no-interaction --no-progress --ignore-platform-reqs --no-scripts",
        checks,
        env={"COMPOSER_CACHE_DIR": "/tmp/composer-cache", "APP_ENV": "testing"},
        caches={"scupper-cache-composer": "/tmp/composer-cache"},
    )


def py_plan(root: Path) -> Plan | None:
    has_pyproject = (root / "pyproject.toml").exists()
    reqs = sorted(p.name for p in root.glob("requirements*.txt"))
    if not has_pyproject and not reqs:
        return None
    if has_pyproject:
        install = "pip install -q -e '.[dev]' 2>/dev/null || pip install -q -e ."
    else:
        install = " && ".join(f"pip install -q -r {r}" for r in reqs)
    checks = [Check("compile", "python -m compileall -q -x '/(\\.venv|venv|node_modules)/' .")]
    if any(root.rglob("test_*.py")) or (root / "tests").is_dir():
        checks.append(Check("test", "pip install -q pytest >/dev/null 2>&1; python -m pytest -q -x"))
    return Plan("py", "python:3.12-slim", install, checks, caches={"scupper-cache-pip": "/root/.cache/pip"})


def plans_for(root: Path, languages: set[str]) -> list[Plan]:
    out = []
    if "ts" in languages and (p := ts_plan(root)):
        out.append(p)
    if "php" in languages and (p := php_plan(root)):
        out.append(p)
    if "py" in languages and (p := py_plan(root)):
        out.append(p)
    return out


@dataclass
class Outcome:
    language: str
    install_ok: bool
    checks: dict[str, bool]
    log_tail: str = ""
    timed_out: bool = False

    def to_dict(self) -> dict[str, Any]:
        return {
            "language": self.language,
            "install_ok": self.install_ok,
            "checks": self.checks,
            "timed_out": self.timed_out,
            "log_tail": self.log_tail,
        }


def script(plan: Plan) -> str:
    lines = [
        # Links to the original repo's node_modules/vendor (used for scanning) aren't valid in here.
        'for d in node_modules vendor .venv; do [ -L "$d" ] && rm -f "$d"; done',
        f'( {plan.install} ) > /tmp/install.log 2>&1; echo "{MARK} install $?"; tail -n 30 /tmp/install.log',
    ]
    for c in plan.checks:
        lines.append(
            f'( {c.command} ) > /tmp/{c.name}.log 2>&1; rc=$?; echo "{MARK} {c.name} $rc"; [ $rc -ne 0 ] && tail -n 40 /tmp/{c.name}.log'
        )
    lines.append("true")
    return "\n".join(lines)


def run(checkout: Path, plan: Plan, timeout: float = 3600) -> Outcome:
    box = DockerSandbox(checkout, plan.image, network=True, memory="6g", env=plan.env, volumes=plan.caches)
    res: SandboxResult = box.run(script(plan), timeout=timeout)
    marks = dict(re.findall(rf"{MARK} (\S+) (\d+)", res.stdout))
    install_ok = marks.get("install") == "0"
    checks = {c.name: marks.get(c.name) == "0" for c in plan.checks}
    tail = (res.stdout + res.stderr)[-4000:]
    return Outcome(plan.language, install_ok, checks, tail, res.timed_out)


def judge(baseline: Outcome, after: Outcome) -> tuple[bool, list[str]]:
    """Did anything that worked on the baseline stop working?"""
    problems = []
    if baseline.install_ok and not after.install_ok:
        problems.append(f"{after.language}: install broke")
    for name, ok in baseline.checks.items():
        if ok and not after.checks.get(name):
            problems.append(f"{after.language}: `{name}` passed before and fails now")
    return not problems, problems


def comparable(baseline: Outcome) -> bool:
    """Is there anything the baseline proves? (install and at least one check passed)"""
    return baseline.install_ok and any(baseline.checks.values())
