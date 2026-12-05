"""A disposable Docker container for building and testing a change.

The repository is mounted read-only and copied into the container, so
nothing a build or test does can touch the real checkout. Used from M2 on
to verify removals; in M0 it's the runner and its checks.
"""

from __future__ import annotations

import shlex
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

#: Default images per stack. Pinned by tag; digests come with M2.
NODE_IMAGE = "node:{major}-bookworm-slim"
PHP_IMAGE = "php:{version}-cli-bookworm"


@dataclass
class SandboxResult:
    command: str
    exit_code: int
    stdout: str
    stderr: str
    timed_out: bool = False

    @property
    def ok(self) -> bool:
        return self.exit_code == 0 and not self.timed_out


class SandboxError(RuntimeError):
    pass


def _text(out: str | bytes | None) -> str:
    return out.decode(errors="replace") if isinstance(out, bytes) else (out or "")


def docker_available() -> bool:
    if shutil.which("docker") is None:
        return False
    try:
        return subprocess.run(["docker", "info"], capture_output=True, timeout=20).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


class DockerSandbox:
    """Runs commands against a private copy of ``repo`` inside ``image``.

    ``network=False`` (the default) runs with no network, so a build can't
    fetch or send anything; installs happen in an explicit step that turns it on.
    """

    def __init__(
        self,
        repo: str | Path,
        image: str,
        *,
        network: bool = False,
        memory: str = "4g",
        env: dict[str, str] | None = None,
        volumes: dict[str, str] | None = None,
    ):
        self.repo = Path(repo).resolve()
        if not self.repo.is_dir():
            raise SandboxError(f"not a directory: {self.repo}")
        self.image = image
        self.network = network
        self.memory = memory
        self.env = env or {}
        #: Named Docker volumes for package caches, so repeated installs are fast.
        self.volumes = volumes or {}

    def _docker_cmd(self, script: str) -> list[str]:
        return [
            "docker",
            "run",
            "--rm",
            "--network",
            "bridge" if self.network else "none",
            "--memory",
            self.memory,
            "--security-opt",
            "no-new-privileges",
            *[a for k, v in self.env.items() for a in ("-e", f"{k}={v}")],
            *[a for name, path in self.volumes.items() for a in ("-v", f"{name}:{path}")],
            "-v",
            f"{self.repo}:/src:ro",
            "-w",
            "/work",
            self.image,
            "sh",
            "-c",
            f"mkdir -p /work && cp -a /src/. /work/ && {script}",
        ]

    def run(self, command: str | list[str], timeout: float = 1800) -> SandboxResult:
        script = command if isinstance(command, str) else shlex.join(command)
        try:
            p = subprocess.run(self._docker_cmd(script), capture_output=True, text=True, timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            return SandboxResult(script, -1, _text(exc.stdout), _text(exc.stderr), timed_out=True)
        except FileNotFoundError as exc:
            raise SandboxError("docker isn't installed or isn't on PATH") from exc
        return SandboxResult(script, p.returncode, p.stdout, p.stderr)
