"""Where Scupper keeps its own tools and state, and how it finds runtimes.

Scupper never installs anything into the repository it scans. Detector
versions are pinned here and installed into Scupper's own cache.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
from pathlib import Path

KNIP_VERSION = "6.52.0"
#: knip 6 needs Node ^20.19 or >=22.12.
KNIP_MIN_NODE = 20
PHPSTAN_VERSION = "2.4.0"
SHIPMONK_VERSION = "1.5.0"


class ToolchainError(RuntimeError):
    """A runtime or tool Scupper needs is missing or broken. The message says how to fix it."""


def home() -> Path:
    """Scupper's state directory (journal, tool cache). ``SCUPPER_HOME`` overrides it."""
    return Path(os.environ.get("SCUPPER_HOME") or Path.home() / ".scupper")


def cache_dir() -> Path:
    path = home() / "cache"
    path.mkdir(parents=True, exist_ok=True)
    return path


def default_journal() -> Path:
    home().mkdir(parents=True, exist_ok=True)
    return home() / "journal.db"


# ---------------------------------------------------------------- node


def _node_major_of(bin_dir: Path | None) -> int | None:
    node = shutil.which("node", path=str(bin_dir)) if bin_dir else shutil.which("node")
    if node is None:
        return None
    try:
        out = subprocess.run([node, "--version"], capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    m = re.match(r"v(\d+)", out.strip())
    return int(m.group(1)) if m else None


def _version_key(name: str) -> tuple[int, ...]:
    return tuple(int(x) for x in re.findall(r"\d+", name))


def node_bin_dir(want_major: int | None) -> Path | None:
    """A directory holding a ``node`` that satisfies the project's major version.

    ``None`` means the ``node`` on PATH is fine. Looks in nvm's install
    directory when PATH has the wrong major version.
    """
    if want_major is None or _node_major_of(None) == want_major:
        if shutil.which("node") is None:
            raise ToolchainError("node isn't installed or isn't on PATH")
        return None
    nvm = Path(os.environ.get("NVM_DIR") or Path.home() / ".nvm") / "versions" / "node"
    if nvm.is_dir():
        matches = sorted(
            (d for d in nvm.iterdir() if d.name.startswith(f"v{want_major}.")),
            key=lambda d: _version_key(d.name),
        )
        if matches:
            return matches[-1] / "bin"
    have = _node_major_of(None)
    raise ToolchainError(
        f"the project wants Node {want_major}, but PATH has Node {have or 'none'} "
        f"and nvm has no v{want_major}; install it with `nvm install {want_major}`"
    )


def node_env(want_major: int | None) -> dict[str, str]:
    env = dict(os.environ)
    bin_dir = node_bin_dir(want_major)
    if bin_dir is not None:
        env["PATH"] = f"{bin_dir}{os.pathsep}{env.get('PATH', '')}"
    return env


# ---------------------------------------------------------------- php


def php_tools_dir() -> Path:
    """PHPStan and shipmonk's dead-code-detector, installed once per pinned version."""
    path = cache_dir() / f"php-tools-phpstan{PHPSTAN_VERSION}-shipmonk{SHIPMONK_VERSION}"
    rules = path / "vendor" / "shipmonk" / "dead-code-detector" / "rules.neon"
    if rules.is_file():
        return path
    for exe in ("php", "composer"):
        if shutil.which(exe) is None:
            raise ToolchainError(f"{exe} isn't installed or isn't on PATH")
    path.mkdir(parents=True, exist_ok=True)
    (path / "composer.json").write_text(
        json.dumps(
            {
                "require": {
                    "phpstan/phpstan": PHPSTAN_VERSION,
                    "shipmonk/dead-code-detector": SHIPMONK_VERSION,
                },
                "config": {"sort-packages": True},
            },
            indent=2,
        )
    )
    result = subprocess.run(
        ["composer", "install", "--no-interaction", "--no-progress", "--quiet"],
        cwd=path,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0 or not rules.is_file():
        raise ToolchainError(f"couldn't install PHPStan and shipmonk into {path}:\n{result.stderr.strip()}")
    return path
