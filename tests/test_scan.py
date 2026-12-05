"""The scan as a Jackline run, with detectors stubbed, plus the CLI on top."""

from __future__ import annotations

import json
from pathlib import Path

import jackline as jl
import pytest

from scupper import cli
from scupper.adapters import engine, php, ts
from scupper.scan import replay, scan

FIXTURES = Path(__file__).parent / "fixtures"


@pytest.fixture
def repo(tmp_path):
    root = tmp_path / "repo"
    (root / "node_modules").mkdir(parents=True)
    (root / "app").mkdir()
    (root / "vendor").mkdir()
    (root / "vendor" / "autoload.php").write_text("<?php")
    (root / "package.json").write_text(json.dumps({"dependencies": {"next": "15"}}))
    (root / "composer.json").write_text(
        json.dumps({"require": {"laravel/framework": "^11"}, "autoload": {"psr-4": {"App\\": "app/"}}})
    )
    return root


@pytest.fixture
def detectors(monkeypatch, repo):
    calls = []

    def fake_knip(root, node_major):
        calls.append("knip")
        return {"report": json.loads((FIXTURES / "knip" / "report.json").read_text()), "warnings": ["slow"]}

    def fake_shipmonk(root, source_dirs):
        calls.append("shipmonk")
        report = (FIXTURES / "php" / "report.json").read_text().replace("/repo", str(repo))
        return {"report": json.loads(report)}

    monkeypatch.setattr(ts, "run_knip", fake_knip)
    monkeypatch.setattr(php, "run_shipmonk", fake_shipmonk)
    return calls


async def test_a_scan_is_a_journaled_jackline_run(repo, detectors, tmp_path):
    journal = tmp_path / "journal.db"
    result = await scan(repo, journal, "legacy")
    assert detectors == ["knip", "shipmonk"]
    assert result.stack.languages == ["ts", "php"]
    assert {c.detector for c in result.candidates} == {"knip", "shipmonk"}
    assert len(result.candidates) == 9
    # Sorted by kind: files first, dependencies last.
    assert result.candidates[0].kind == "file" and result.candidates[-1].kind == "dev_dependency"
    assert result.warnings == ["knip: slow"] and result.errors == []

    intents = [
        e["target"] for e in jl.journal.entries(result.run_id, journal=journal) if e["kind"] == "intent"
    ]
    assert intents == ["detect_stack", "read_config", "knip", "shipmonk", "gather_evidence"]
    # No git in the fixture repo: nothing can be tier A, but every candidate is assessed.
    assert set(result.assessments) == {c.id for c in result.candidates}
    assert {result.tier(c) for c in result.candidates} <= {"B", "C"}


async def test_a_scan_replays_offline_without_running_detectors(repo, detectors, tmp_path):
    journal = tmp_path / "journal.db"
    live = await scan(repo, journal, "legacy")
    detectors.clear()
    again = await replay(live.run_id, journal)
    assert detectors == []
    assert again.candidates == live.candidates and again.run_id == live.run_id


async def test_a_failing_detector_is_reported_and_the_rest_still_runs(repo, detectors, monkeypatch, tmp_path):
    def broken(root, node_major):
        raise ts.DetectorError("knip failed (exit 2): boom")

    monkeypatch.setattr(ts, "run_knip", broken)
    result = await scan(repo, tmp_path / "journal.db", "legacy")
    assert result.errors == ["knip: knip failed (exit 2): boom"]
    assert {c.detector for c in result.candidates} == {"shipmonk"}


async def test_missing_installs_skip_the_detector_with_a_hint(repo, detectors, tmp_path):
    (repo / "node_modules").rmdir()
    result = await scan(repo, tmp_path / "journal.db", "legacy")
    assert detectors == ["shipmonk"]
    assert any("npm install" in w for w in result.warnings)


def test_cli_scan_and_replay(repo, detectors, tmp_path, capsys):
    journal = str(tmp_path / "journal.db")
    assert cli.main(["--journal", journal, "scan", str(repo), "--limit", "3", "--detectors", "legacy"]) == 0
    out = capsys.readouterr().out
    assert "PHP (laravel 11)" in out and "9 candidates" in out and "… 6 more" in out
    run_id = out.split("run:")[1].split()[0]

    assert cli.main(["--journal", journal, "replay", run_id, "--json", "--kind", "method"]) == 0
    data = json.loads(capsys.readouterr().out)
    assert [c["symbol"] for c in data["candidates"]] == ["App\\Services\\Billing::refund"]


def test_cli_replay_without_a_journal_is_an_error(tmp_path, capsys):
    assert cli.main(["--journal", str(tmp_path / "nope.db"), "replay", "scan-x"]) == 2
    assert "no journal" in capsys.readouterr().err
    assert not (tmp_path / "nope.db").exists()


# ---------------------------------------------------------------- the engine (the default)

ENGINE_OUT = {
    "engine": "0.0.1",
    "frameworks": ["laravel"],
    "stats": {"languages": {"php": {"files": 3, "lines": 40, "parse_errors": 0, "entry_files": 1}}},
    "warnings": [],
    "candidates": [
        {
            "language": "php",
            "kind": "method",
            "symbol": "App\\Services\\Billing::refund",
            "file": "app/Services/Billing.php",
            "line": 42,
            "reason": "nothing reachable uses this member by name",
            "details": {"overrides": [], "lines": 3, "parse_errors": False},
        },
        {
            "language": "py",
            "kind": "function",
            "symbol": "src/shop/tasks.py#never_sent",
            "file": "src/shop/tasks.py",
            "line": 5,
            "reason": "no reachable code uses it",
            "details": {"overrides": [], "lines": 2, "parse_errors": False},
        },
    ],
}


@pytest.fixture
def fake_engine(monkeypatch):
    calls = []

    def run(root):
        calls.append(root)
        return ENGINE_OUT

    monkeypatch.setattr(engine, "run_engine", run)
    return calls


async def test_the_engine_is_the_default_and_needs_no_installs(repo, detectors, fake_engine, tmp_path):
    (repo / "node_modules").rmdir()
    result = await scan(repo, tmp_path / "journal.db")
    assert fake_engine == [str(repo.resolve())] and detectors == []  # knip/shipmonk not run
    assert {c.detector for c in result.candidates} == {"scupper"}
    assert {c.language for c in result.candidates} == {"php", "py"}
    assert result.engine["frameworks"] == ["laravel"] and result.detectors == "engine"
    assert not any("is missing" in w for w in result.warnings)
    again = await replay(result.run_id, tmp_path / "journal.db")
    assert again.candidates == result.candidates and again.engine == result.engine


def test_compare_lists_what_each_side_found(repo, detectors, fake_engine, tmp_path, capsys):
    assert cli.main(["--journal", str(tmp_path / "j.db"), "compare", str(repo), "--json"]) == 0
    data = json.loads(capsys.readouterr().out)
    # Only languages the legacy detectors cover are compared (no Python here).
    assert [c["symbol"] for c in data["only_engine"]] == []
    assert data["both"] == 1  # Billing::refund
    assert len(data["only_legacy"]) == 8
