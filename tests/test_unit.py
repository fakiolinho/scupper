"""Unit tests: candidate model, stack detection, detector normalisation, node resolution."""

from __future__ import annotations

import json
import os
import stat
from pathlib import Path

import pytest

from scupper import stack, toolchain
from scupper.adapters import php, ts
from scupper.candidates import Candidate

FIXTURES = Path(__file__).parent / "fixtures"


def _candidate(**kw) -> Candidate:
    base = dict(
        language="ts",
        kind="export",
        symbol="src/a.ts#x",
        file="src/a.ts",
        line=1,
        detector="knip",
        reason="r",
    )
    return Candidate(**{**base, **kw})


# ---------------------------------------------------------------- candidates


def test_candidate_ids_are_stable_and_ignore_line_and_details():
    a = _candidate(line=1, details={"col": 3})
    b = _candidate(line=99, details={})
    assert a.id == b.id and len(a.id) == 12
    assert _candidate(symbol="src/a.ts#y").id != a.id


def test_candidate_round_trips_and_rejects_unknown_kinds():
    c = _candidate(details={"knip_type": "exports"})
    assert Candidate.from_dict(c.to_dict()) == c
    with pytest.raises(ValueError, match="unknown candidate kind"):
        _candidate(kind="vibes")


# ---------------------------------------------------------------- stack detection


def test_detects_a_nuxt_repo_and_its_node_version(tmp_path):
    (tmp_path / "package.json").write_text(
        json.dumps({"dependencies": {"nuxt": "^4", "vue": "^3"}, "devDependencies": {"vitest": "^3"}})
    )
    (tmp_path / "pnpm-lock.yaml").write_text("")
    (tmp_path / ".nvmrc").write_text("22\n")
    s = stack.detect(tmp_path)
    assert s.languages == ["ts"]
    assert s.ts.frameworks == ["nuxt", "vue"] and s.ts.test_runners == ["vitest"]
    assert s.ts.package_manager == "pnpm" and s.ts.node_major == 22
    assert not s.ts.node_modules and "pnpm install" in s.notes[0]


def test_detects_a_laravel_repo_and_its_sources(tmp_path):
    (tmp_path / "composer.json").write_text(
        json.dumps(
            {
                "require": {"php": "^8.1", "laravel/framework": "^10.0"},
                "require-dev": {"pestphp/pest": "^2"},
                "autoload": {"psr-4": {"App\\": "app/", "Database\\Factories\\": "database/factories/"}},
            }
        )
    )
    (tmp_path / "app").mkdir()
    (tmp_path / "vendor").mkdir()
    (tmp_path / "vendor" / "autoload.php").write_text("<?php")
    s = stack.detect(tmp_path)
    assert s.languages == ["php"]
    assert s.php.frameworks == ["laravel"] and s.php.laravel_major == "10"
    assert s.php.source_dirs == ["app"]  # database/factories doesn't exist here
    assert s.php.vendor and s.php.test_runners == ["pest"] and not s.notes


def test_stack_round_trips(tmp_path):
    (tmp_path / "package.json").write_text("{}")
    s = stack.detect(tmp_path)
    assert stack.Stack.from_dict(json.loads(json.dumps(s.to_dict()))) == s


def test_a_repo_with_no_manifests_has_nothing_to_scan(tmp_path):
    s = stack.detect(tmp_path)
    assert s.languages == [] and "nothing to scan" in s.notes[0]


# ---------------------------------------------------------------- knip


def test_knip_report_becomes_candidates():
    raw = {"report": json.loads((FIXTURES / "knip" / "report.json").read_text())}
    found, skipped = ts.normalise(raw, "/repo")
    by_kind = {c.kind: c for c in found}
    assert set(by_kind) == {"dependency", "dev_dependency", "file", "export", "type", "enum_member"}
    assert by_kind["dependency"].symbol == "left-pad" and by_kind["dependency"].file == "package.json"
    assert by_kind["file"].symbol == "src/orphan.ts" and by_kind["file"].line is None
    assert by_kind["export"].symbol == "src/greet.ts#farewell" and by_kind["export"].line == 6
    assert by_kind["enum_member"].symbol == "src/greet.ts#Colour.Old"
    assert all(c.detector == "knip" and c.language == "ts" for c in found)
    # Duplicates and unresolved imports are problems, not dead code.
    assert skipped == {"duplicates": 1, "unresolved": 1}


# ---------------------------------------------------------------- shipmonk


def test_phpstan_report_becomes_candidates_in_sources_only():
    raw = {"report": json.loads((FIXTURES / "php" / "report.json").read_text())}
    found, other = php.normalise(raw, "/repo", ["app"])
    assert [(c.kind, c.symbol, c.file, c.line) for c in found] == [
        ("method", "App\\Services\\Billing::refund", "app/Services/Billing.php", 42),
        ("property", "App\\Services\\Billing::$client", "app/Services/Billing.php", 12),
        ("enum_member", "App\\Enums\\Status::Archived", "app/Enums/Status.php", 9),
    ]
    assert found[2].details["tip"] == "Only used in tests"
    # Test helpers aren't reported; other PHPStan errors are counted, not candidates.
    assert other == {"function.notFound": 1}


def test_phpstan_config_analyses_usage_dirs_but_lives_outside_the_repo(tmp_path, monkeypatch):
    monkeypatch.setenv("SCUPPER_HOME", str(tmp_path / "home"))
    tools = tmp_path / "tools"
    (tools / "vendor" / "shipmonk" / "dead-code-detector").mkdir(parents=True)
    monkeypatch.setattr(php, "php_tools_dir", lambda: tools)
    repo = tmp_path / "repo"
    for d in ("app", "routes", "tests"):
        (repo / d).mkdir(parents=True)
    config = php.phpstan_config(str(repo), ["app"])
    text = config.read_text()
    assert not config.is_relative_to(repo)
    assert all(f'"{repo / d}"' in text for d in ("app", "routes", "tests"))
    assert f'"{repo / "config"}"' not in text  # doesn't exist
    assert "rules.neon" in text and "level: 0" in text


# ---------------------------------------------------------------- node resolution


def _fake_node(bin_dir: Path, version: str) -> None:
    bin_dir.mkdir(parents=True, exist_ok=True)
    node = bin_dir / "node"
    node.write_text(f"#!/bin/sh\necho {version}\n")
    node.chmod(node.stat().st_mode | stat.S_IEXEC)


def test_node_comes_from_nvm_when_path_has_the_wrong_major(tmp_path, monkeypatch):
    _fake_node(tmp_path / "path-bin", "v20.1.0")
    nvm = tmp_path / "nvm"
    _fake_node(nvm / "versions" / "node" / "v22.2.0" / "bin", "v22.2.0")
    _fake_node(nvm / "versions" / "node" / "v22.10.1" / "bin", "v22.10.1")
    monkeypatch.setenv("PATH", str(tmp_path / "path-bin") + os.pathsep + "/usr/bin:/bin")
    monkeypatch.setenv("NVM_DIR", str(nvm))
    assert toolchain.node_bin_dir(None) is None
    assert toolchain.node_bin_dir(20) is None
    assert toolchain.node_bin_dir(22) == nvm / "versions" / "node" / "v22.10.1" / "bin"  # newest, not 22.2
    with pytest.raises(toolchain.ToolchainError, match="nvm install 18"):
        toolchain.node_bin_dir(18)
