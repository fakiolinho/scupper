"""Stack detection: what a repository is built with, read from its manifests.

Nothing here runs project code; it only reads files.
"""

from __future__ import annotations

import json
import re
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

JS_FRAMEWORKS = {
    "nuxt": "nuxt",
    "next": "next",
    "@remix-run/react": "remix",
    "@sveltejs/kit": "sveltekit",
    "astro": "astro",
    "vite": "vite",
    "react": "react",
    "vue": "vue",
    "svelte": "svelte",
    "@angular/core": "angular",
    "express": "express",
    "@nestjs/core": "nestjs",
}
JS_TEST_RUNNERS = {"vitest": "vitest", "jest": "jest", "mocha": "mocha", "@playwright/test": "playwright"}
LOCKFILES = {
    "pnpm-lock.yaml": "pnpm",
    "yarn.lock": "yarn",
    "bun.lockb": "bun",
    "bun.lock": "bun",
    "package-lock.json": "npm",
}


@dataclass
class TsStack:
    package_manager: str
    frameworks: list[str]
    test_runners: list[str]
    typescript: bool
    #: Node major version the project asks for (.nvmrc, .node-version or engines.node).
    node_major: int | None
    node_modules: bool


@dataclass
class PhpStack:
    php_constraint: str | None
    frameworks: list[str]
    #: e.g. "10" for laravel/framework ^10.0.
    laravel_major: str | None
    test_runners: list[str]
    #: Directories with the project's own code (composer psr-4 autoload).
    source_dirs: list[str]
    vendor: bool


@dataclass
class Stack:
    root: str
    ts: TsStack | None = None
    php: PhpStack | None = None
    notes: list[str] = field(default_factory=list)

    @property
    def languages(self) -> list[str]:
        return [name for name in ("ts", "php") if getattr(self, name) is not None]

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> Stack:
        return cls(
            root=data["root"],
            ts=TsStack(**data["ts"]) if data.get("ts") else None,
            php=PhpStack(**data["php"]) if data.get("php") else None,
            notes=list(data.get("notes") or []),
        )


def _read_json(path: Path) -> dict[str, Any] | None:
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return None


def _major(spec: str | None) -> int | None:
    m = re.search(r"\d+", spec or "")
    return int(m.group()) if m else None


def _node_major(root: Path, pkg: dict[str, Any]) -> int | None:
    for name in (".nvmrc", ".node-version"):
        p = root / name
        if p.is_file():
            text = p.read_text().strip()
            if text.startswith("lts/"):
                return None
            if (major := _major(text)) is not None:
                return major
    return _major((pkg.get("engines") or {}).get("node"))


def detect_ts(root: Path, notes: list[str]) -> TsStack | None:
    pkg = _read_json(root / "package.json")
    if pkg is None:
        return None
    deps = {**(pkg.get("dependencies") or {}), **(pkg.get("devDependencies") or {})}
    manager = next((m for f, m in LOCKFILES.items() if (root / f).exists()), "npm")
    if (pm := pkg.get("packageManager")) and isinstance(pm, str):
        manager = pm.split("@", 1)[0]
    has_modules = (root / "node_modules").is_dir()
    if not has_modules:
        notes.append(f"node_modules is missing: run `{manager} install` before scanning")
    return TsStack(
        package_manager=manager,
        frameworks=[name for dep, name in JS_FRAMEWORKS.items() if dep in deps],
        test_runners=[name for dep, name in JS_TEST_RUNNERS.items() if dep in deps],
        typescript="typescript" in deps or (root / "tsconfig.json").exists(),
        node_major=_node_major(root, pkg),
        node_modules=has_modules,
    )


def detect_php(root: Path, notes: list[str]) -> PhpStack | None:
    composer = _read_json(root / "composer.json")
    if composer is None:
        return None
    require = {**(composer.get("require") or {}), **(composer.get("require-dev") or {})}
    frameworks = []
    laravel = require.get("laravel/framework")
    if laravel:
        frameworks.append("laravel")
    if any(k.startswith("symfony/framework-bundle") for k in require):
        frameworks.append("symfony")
    runners = [
        name for dep, name in (("pestphp/pest", "pest"), ("phpunit/phpunit", "phpunit")) if dep in require
    ]
    sources: list[str] = []
    for spec in ((composer.get("autoload") or {}).get("psr-4") or {}).values():
        for d in spec if isinstance(spec, list) else [spec]:
            d = d.rstrip("/")
            if d and (root / d).is_dir() and d not in sources:
                sources.append(d)
    if not sources and (root / "src").is_dir():
        sources.append("src")
    has_vendor = (root / "vendor" / "autoload.php").is_file()
    if not has_vendor:
        notes.append("vendor/autoload.php is missing: run `composer install` before scanning")
    m = re.search(r"\d+", laravel or "")
    return PhpStack(
        php_constraint=(composer.get("require") or {}).get("php"),
        frameworks=frameworks,
        laravel_major=m.group() if m else None,
        test_runners=runners,
        source_dirs=sources,
        vendor=has_vendor,
    )


def detect(root: str | Path) -> Stack:
    root = Path(root).resolve()
    if not root.is_dir():
        raise FileNotFoundError(f"not a directory: {root}")
    notes: list[str] = []
    stack = Stack(root=str(root), ts=detect_ts(root, notes), php=detect_php(root, notes), notes=notes)
    if not stack.languages:
        notes.append("no package.json or composer.json found: nothing to scan")
    return stack
