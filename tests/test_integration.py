"""Real detectors on small fixture projects, and the Docker sandbox.

Run with ``pytest -m integration`` (needs node, php, composer) and
``pytest -m docker`` (needs a Docker daemon). They're skipped by default.
"""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest

from scupper.sandbox import DockerSandbox, docker_available
from scupper.scan import scan

FIXTURES = Path(__file__).parent / "fixtures"


def _copy(name: str, tmp_path: Path) -> Path:
    dest = tmp_path / name
    shutil.copytree(FIXTURES / name, dest)
    return dest


@pytest.mark.integration
async def test_knip_finds_the_planted_dead_code(tmp_path, monkeypatch):
    monkeypatch.setenv("SCUPPER_HOME", str(tmp_path / "home"))
    repo = _copy("ts-app", tmp_path)
    (repo / "node_modules").mkdir()
    result = await scan(repo, tmp_path / "journal.db", "legacy")
    assert result.errors == [], result.errors
    found = {(c.kind, c.symbol) for c in result.candidates}
    assert ("file", "src/orphan.ts") in found
    assert ("export", "src/greet.ts#farewell") in found
    assert ("type", "src/greet.ts#Unused") in found
    assert ("dependency", "left-pad") in found
    assert ("export", "src/greet.ts#greet") not in found


@pytest.mark.integration
async def test_shipmonk_finds_the_planted_dead_code(tmp_path, monkeypatch):
    monkeypatch.setenv("SCUPPER_HOME", str(tmp_path / "home"))
    repo = _copy("php-app", tmp_path)
    subprocess.run(["composer", "dump-autoload", "--quiet"], cwd=repo, check=True)
    result = await scan(repo, tmp_path / "journal.db", "legacy")
    assert result.errors == [], result.errors
    found = {(c.kind, c.symbol) for c in result.candidates}
    assert ("method", "App\\Greeter::farewell") in found
    assert ("property", "App\\Greeter::$unusedProperty") in found
    assert ("method", "App\\Greeter::greet") not in found


needs_docker = pytest.mark.skipif(not docker_available(), reason="Docker isn't running")


@pytest.mark.docker
@needs_docker
def test_the_sandbox_works_on_a_private_copy(tmp_path):
    repo = _copy("ts-app", tmp_path)
    box = DockerSandbox(repo, "alpine:3.20")
    result = box.run("cat src/index.ts && echo changed > src/index.ts && touch /src/x 2>/dev/null || echo ro")
    assert result.ok, result.stderr
    assert "greet" in result.stdout and result.stdout.strip().endswith("ro")
    # The real checkout is untouched.
    assert "greet" in (repo / "src" / "index.ts").read_text()
    assert not (repo / "x").exists()


@pytest.mark.docker
@needs_docker
def test_the_sandbox_has_no_network_by_default(tmp_path):
    repo = _copy("ts-app", tmp_path)
    result = DockerSandbox(repo, "alpine:3.20").run("wget -q -T 5 -O- http://example.com", timeout=60)
    assert not result.ok


def _engine_built() -> bool:
    from scupper.adapters import engine

    try:
        engine.binary()
        return True
    except Exception:
        return False


@pytest.mark.skipif(not _engine_built(), reason="scupper-engine isn't built")
async def test_the_engine_on_the_python_fixture(tmp_path, monkeypatch):
    monkeypatch.setenv("SCUPPER_HOME", str(tmp_path / "home"))
    repo = tmp_path / "py"
    shutil.copytree(FIXTURES / "engine" / "py", repo)
    result = await scan(repo, tmp_path / "journal.db")
    assert result.errors == [], result.errors
    found = sorted((c.kind, c.symbol) for c in result.candidates)
    assert found == [
        ("dependency", "pyyaml"),
        ("dependency", "requests"),
        ("dev_dependency", "black"),
        ("file", "src/shop/orphan.py"),
        ("function", "src/shop/pricing.py#discount"),
        ("function", "src/shop/tasks.py#never_sent"),
        ("function", "src/shop/web.py#helper_unused"),
        ("method", "src/shop/pricing.py#Cart.unused"),
    ]
    # No git in the copy: nothing is tier A, but every candidate is assessed.
    assert {result.tier(c) for c in result.candidates} == {"B"}
