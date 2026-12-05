"""M1: evidence (text search, routes, conventions, vendor, git history), tiers, config and the report."""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

import pytest

from scupper import config as config_mod
from scupper.candidates import Candidate
from scupper.evidence import gather, laravel, vendor
from scupper.evidence.history import GitHistory
from scupper.evidence.textsearch import TextIndex, file_needles, patterns_for
from scupper.report import render
from scupper.scan import ScanResult
from scupper.stack import Stack
from scupper.tiers import Assessment, assess

OLD = {"age": {"age_days": 400, "last_changed": 1, "author": "a", "uncommitted": False}}


def cand(**kw) -> Candidate:
    base = dict(
        language="php",
        kind="method",
        symbol="App\\Foo::bar",
        file="app/Foo.php",
        line=10,
        detector="shipmonk",
        reason="Unused App\\Foo::bar",
    )
    return Candidate(**{**base, **kw})


def write(root: Path, files: dict[str, str]) -> None:
    for rel, text in files.items():
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        (root / rel).write_text(text)


def git(root: Path, *args: str, date: str | None = None) -> None:
    env = {
        "GIT_AUTHOR_NAME": "Ann",
        "GIT_AUTHOR_EMAIL": "a@x",
        "GIT_COMMITTER_NAME": "Ann",
        "GIT_COMMITTER_EMAIL": "a@x",
        "PATH": "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin",
    }
    if date:
        env |= {"GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date}
    subprocess.run(["git", *args], cwd=root, check=True, capture_output=True, env=env)


# ---------------------------------------------------------------- text search


def test_text_search_ignores_the_own_file_docs_and_lockfiles(tmp_path):
    write(
        tmp_path,
        {
            "src/greet.ts": "export function farewell() {}\nfarewell();\n",
            "README.md": "call farewell() to say bye",
            "package-lock.json": '{"farewell": 1}',
            "src/other.ts": "const farewellMessage = 1;\n",
        },
    )
    index = TextIndex(tmp_path)
    pattern, pre = patterns_for("export", "ts", "src/greet.ts#farewell", "src/greet.ts")
    assert index.search(re.compile(pattern), pre, exclude={"src/greet.ts"}) == (
        [],
        0,
    )  # farewellMessage isn't a hit

    write(tmp_path, {"src/uses.vue": "<script>import { farewell } from './greet'</script>"})
    hits, n = TextIndex(tmp_path).search(re.compile(pattern), pre, exclude={"src/greet.ts"})
    assert n == 1 and hits[0].file == "src/uses.vue" and hits[0].line == 1


def test_file_needles_cover_index_files_and_sass_partials():
    assert file_needles("app/components/Breadcrumb/index.vue") == [
        "Breadcrumb/index",
        "Breadcrumb",
        "index.vue",
    ]
    assert file_needles("app/assets/scss/amp/_vars.scss") == ["vars", "amp/vars", "_vars.scss"]


def test_php_member_patterns_look_for_calls_and_strings_not_bare_words():
    pattern, _ = patterns_for("method", "php", "App\\Foo::refund", "app/Foo.php")
    rx = re.compile(pattern)
    assert (
        rx.search("$billing->refund($x)")
        and rx.search("[Foo::class, 'refund']")
        and rx.search("'Foo@refund'")
    )
    assert not rx.search("// refund policy") and not rx.search("$refundTotal")


# ---------------------------------------------------------------- Laravel


def test_route_usages_resolve_every_route_style(tmp_path):
    write(
        tmp_path,
        {
            "routes/api.php": """<?php
Route::group(['namespace' => 'API'], function () {
    Route::get('brands', 'BrandsController@index');
    Route::apiResource('orders', 'OrdersController', ['except' => ['update']]);
    Route::post('pay', [App\\Http\\Controllers\\PayController::class, 'store']);
    Route::controller(ReportController::class)->group(function () {});
    Route::get('hook', WebhookController::class);
});
"""
        },
    )
    used = laravel.route_usages(tmp_path)
    assert laravel.routed("App\\Http\\Controllers\\API\\BrandsController::index", used) == [
        "routes/api.php:3"
    ]
    assert laravel.routed(
        "App\\Http\\Controllers\\Admin\\BrandsController::index", used
    )  # matched by short name
    assert laravel.routed("App\\X\\OrdersController::destroy", used)
    assert laravel.routed("App\\X\\PayController::store", used)
    assert laravel.routed("App\\X\\ReportController::anything", used)
    assert laravel.routed("App\\X\\WebhookController::__invoke", used)
    assert not laravel.routed("App\\X\\BrandsController::show", used)


def test_eloquent_relationships_are_asked_about_and_property_access_counts(tmp_path):
    write(
        tmp_path,
        {
            "app/Item.php": "<?php\nclass Item {\n  public function productList()\n  {\n    return $this->belongsTo(ProductList::class);\n  }\n  public function owner() { return $this->belongsTo(User::class); }\n}\n",
            "app/Show.php": "<?php echo $item->owner->name;",
        },
    )
    git(tmp_path, "init", "-q")
    git(tmp_path, "add", ".")
    git(tmp_path, "commit", "-qm", "init", date="2024-01-01T00:00:00")
    cands = [
        cand(symbol="App\\Item::productList", file="app/Item.php", line=3),
        cand(symbol="App\\Item::owner", file="app/Item.php", line=7),
    ]
    ev = gather(str(tmp_path), cands, config_mod.Config(), laravel_app=True)
    first = assess(cands[0], ev[cands[0].id], config_mod.Config())
    assert first.tier == "B" and "Eloquent relationship" in first.reasons[0]
    assert assess(cands[1], ev[cands[1].id], config_mod.Config()).tier == "C"  # $item->owner


def test_laravel_conventions():
    assert laravel.convention("method", "App\\Traits\\UsesUuid::bootUsesUuid")
    assert laravel.convention("method", "App\\User::scopeActive")
    assert laravel.convention("method", "App\\User::getFullNameAttribute")
    assert laravel.convention("property", "App\\Http\\Controllers\\Auth\\LoginController::$redirectTo")
    assert laravel.convention("method", "App\\User::refund") is None


def test_vendor_references_find_members_a_package_reads_by_name(tmp_path):
    write(
        tmp_path,
        {
            "vendor/acme/revisions/src/Revisionable.php": "<?php if (isset($this->revisionEnabled)) {}",
            "vendor/acme/other/src/X.php": "<?php function unrelated() {}",
        },
    )
    found = vendor.references(tmp_path, {"revisionEnabled": "property", "calculateStats": "method"})
    assert found == {"revisionEnabled": ["vendor/acme/revisions/src/Revisionable.php:1"]}


# ---------------------------------------------------------------- git history


def test_git_history_ages_lines_and_flags_uncommitted_files(tmp_path):
    write(tmp_path, {"a.php": "<?php\nold();\n", "b.php": "<?php\n"})
    git(tmp_path, "init", "-q")
    git(tmp_path, "add", ".")
    git(tmp_path, "commit", "-qm", "init", date="2024-01-01T00:00:00")
    write(tmp_path, {"b.php": "<?php\nchanged();\n"})
    h = GitHistory(tmp_path)
    assert h.of_line("a.php", 2).author == "Ann" and h.of_line("a.php", 2).days() > 300
    assert h.of_file("b.php").uncommitted and h.of_file("b.php").days() == 0
    plain = tmp_path.parent / (tmp_path.name + "-plain")
    plain.mkdir()
    assert not GitHistory(plain).available and GitHistory(plain).of_file("x").days() is None


# ---------------------------------------------------------------- tiers


@pytest.mark.parametrize(
    ("candidate", "evidence", "tier", "why"),
    [
        (cand(), OLD, "A", None),
        (
            cand(),
            {**OLD, "text_ref_count": 2, "text_refs": [{"file": "x.php", "line": 3}]},
            "C",
            "named in 2 other places",
        ),
        (cand(), {**OLD, "routes": ["routes/api.php:3"]}, "C", "used by a route"),
        (cand(), {**OLD, "vendor_refs": ["vendor/p/X.php:1"]}, "C", "installed package"),
        (cand(), {**OLD, "keep": "`@scupper-keep` comment"}, "C", "kept by"),
        (cand(symbol="App\\Foo::__toString"), OLD, "C", "magic method"),
        (
            cand(kind="property", details={"identifier": "shipmonk.deadProperty.neverWritten"}),
            OLD,
            "C",
            "never written",
        ),
        (cand(), {"age": {"age_days": 3}}, "B", "changed 3 days ago"),
        (cand(), {"age": {"uncommitted": True, "age_days": 0}}, "B", "uncommitted"),
        (cand(), {"age": {"no_git": True}}, "B", "no git history"),
        (cand(kind="enum_member"), OLD, "B", "enum values"),
        (cand(reason="Unused App\\Foo::bar (all usages excluded by tests excluder)"), OLD, "B", "only tests"),
        (cand(symbol="App\\TestimonialService::bar"), OLD, "A", None),  # "test" in a name isn't test-only
        (cand(), {**OLD, "in_interface": True}, "B", "interface method"),
        (cand(symbol="App\\Http\\Controllers\\FooController::bar"), OLD, "B", "no route found"),
        (cand(details={"analysis_errors_in_file": 2}), OLD, "B", "couldn't fully analyse"),
        (
            cand(language="ts", kind="file", symbol="src/a.spec.js", file="src/a.spec.js", line=None),
            OLD,
            "C",
            "test file",
        ),
        (
            cand(language="ts", kind="file", symbol="babel.config.js", file="babel.config.js", line=None),
            OLD,
            "C",
            "tool config",
        ),
        (
            cand(language="ts", kind="file", symbol="src/x.mock.js", file="src/x.mock.js", line=None),
            OLD,
            "B",
            "test helper",
        ),
        (
            cand(language="ts", kind="file", symbol="a/s.scss", file="a/s.scss", line=None),
            OLD,
            "B",
            "stylesheets",
        ),
        (
            cand(language="ts", kind="dependency", symbol="lodash", file="package.json", line=3),
            OLD,
            "B",
            "tools can load packages",
        ),
        (
            cand(
                language="ts",
                kind="dev_dependency",
                symbol="@vue/cli-plugin-unit-jest",
                file="package.json",
                line=3,
            ),
            OLD,
            "C",
            "plugin, preset",
        ),
        (
            cand(
                language="ts",
                kind="export",
                symbol="src/a.ts#x",
                file="src/a.ts",
                details={"detector_error": "Error loading nuxt.config.ts"},
            ),
            OLD,
            "B",
            "detector hit an error",
        ),
    ],
)
def test_tiers(candidate, evidence, tier, why):
    a = assess(candidate, evidence, config_mod.Config())
    assert a.tier == tier, a.reasons
    if why:
        assert any(why in r for r in a.reasons), a.reasons
    else:
        assert a.reasons == []


def test_min_age_is_configurable():
    young = {"age": {"age_days": 10}}
    assert assess(cand(), young, config_mod.Config(min_age_days=7)).tier == "A"
    assert assess(cand(), young, config_mod.Config()).tier == "B"


# ---------------------------------------------------------------- config


def test_config_file(tmp_path):
    assert config_mod.load(tmp_path) == config_mod.Config()
    (tmp_path / "scupper.toml").write_text(
        '[scan]\nmin_age_days = 7\n[keep]\nsymbols = ["App\\\\Legacy\\\\*", "src/sdk/**"]\n'
    )
    c = config_mod.load(tmp_path)
    assert c.min_age_days == 7
    assert c.kept_by("App\\Legacy\\Old::x", "app/Legacy/Old.php") == "App\\Legacy\\*"
    assert c.kept_by("src/sdk/index.ts#x", "src/sdk/index.ts") == "src/sdk/**"
    assert c.kept_by("App\\New::x", "app/New.php") is None
    (tmp_path / "scupper.toml").write_text("[scan\n")
    with pytest.raises(config_mod.ConfigError):
        config_mod.load(tmp_path)


# ---------------------------------------------------------------- gather, end to end


def test_gather_on_a_small_laravel_repo(tmp_path):
    write(
        tmp_path,
        {
            "app/Http/Controllers/BrandsController.php": "<?php\nclass BrandsController {\n  public function index() {}\n  // @scupper-keep\n  public function legacy() {}\n  public function unused() {}\n}\n",
            "routes/api.php": "<?php Route::get('b', 'BrandsController@index');",
        },
    )
    git(tmp_path, "init", "-q")
    git(tmp_path, "add", ".")
    git(tmp_path, "commit", "-qm", "init", date="2024-01-01T00:00:00")
    sym = "App\\Http\\Controllers\\BrandsController::"
    cands = [
        cand(symbol=sym + m, file="app/Http/Controllers/BrandsController.php", line=n)
        for m, n in (("index", 3), ("legacy", 5), ("unused", 6))
    ]
    ev = gather(str(tmp_path), cands, config_mod.Config(), laravel_app=True)
    tiers = {c.symbol.rsplit("::")[-1]: assess(c, ev[c.id], config_mod.Config()).tier for c in cands}
    assert tiers == {"index": "C", "legacy": "C", "unused": "B"}  # unused controller action: ask
    assert ev[cands[0].id]["routes"] == ["routes/api.php:1"]
    assert ev[cands[2].id]["age"]["author"] == "Ann"


# ---------------------------------------------------------------- report


def test_report_has_a_summary_and_one_section_per_tier():
    a, b, c = cand(symbol="App\\A::x"), cand(symbol="App\\B::y", kind="enum_member"), cand(symbol="App\\C::z")
    result = ScanResult(
        run_id="scan-1",
        root="/work/shop",
        stack=Stack(root="/work/shop"),
        candidates=[a, b, c],
        evidence={a.id: OLD, b.id: OLD, c.id: OLD},
        assessments={
            a.id: Assessment("A", []),
            b.id: Assessment("B", ["enum values can be stored"]),
            c.id: Assessment("C", ["named in 2 other places, e.g. x.php:1"]),
        },
    )
    md = render(result)
    assert md.startswith("# Dead code report: shop")
    assert "| method | 1 | 0 | 1 | 2 |" in md and "| **all** | **1** | **1** | **1** | **3** |" in md
    assert "## Tier A" in md and "`A::x`" in md and "1.1 y" in md
    assert "enum values can be stored" in md
    assert "1 × named in other files (text reference)" in md


def test_dependencies_only_dead_code_uses_go_with_that_code():
    dep = cand(
        language="py",
        kind="dependency",
        symbol="pyyaml",
        file="pyproject.toml",
        line=5,
        details={"only_dead_code": True},
    )
    a = assess(dep, OLD, config_mod.Config())
    assert a.tier == "B" and "remove it together with that code" in a.reasons[0]


def test_engine_rules_overrides_and_parse_errors():
    implementer = cand(details={"overrides": ["App\\Contracts\\Pay::refund"]})
    a = assess(implementer, OLD, config_mod.Config())
    assert a.tier == "B" and "remove them together" in a.reasons[0]
    broken = cand(details={"parse_errors": True})
    assert assess(broken, OLD, config_mod.Config()).tier == "B"


def test_php_class_files_are_searched_by_fqn_and_code_position(tmp_path):
    write(
        tmp_path,
        {
            "app/Http/Requests/Questions/Update.php": "<?php namespace App\\Http\\Requests\\Questions; class Update {}",
            "app/Console/Sync.php": "<?php // Update the purchases in bulk\n",
            "app/Http/Controllers/Q.php": "<?php use App\\Http\\Requests\\Questions\\Update as UpdateRequest;",
        },
    )
    pattern, pre = patterns_for(
        "file",
        "php",
        "app/Http/Requests/Questions/Update.php",
        "app/Http/Requests/Questions/Update.php",
        {"declares": ["App\\Http\\Requests\\Questions\\Update"]},
    )
    hits, n = TextIndex(tmp_path).search(
        re.compile(pattern), pre, exclude={"app/Http/Requests/Questions/Update.php"}
    )
    assert n == 1 and hits[0].file == "app/Http/Controllers/Q.php"  # the comment "Update the ..." isn't a hit


def test_references_from_dead_files_dont_count(tmp_path):
    write(
        tmp_path,
        {
            "app/A/LoginController.php": "<?php namespace App\\A; class LoginController extends Controller {}",
            "app/B/LoginController.php": "<?php namespace App\\B; class LoginController extends Controller {}",
        },
    )
    git(tmp_path, "init", "-q")
    git(tmp_path, "add", ".")
    git(tmp_path, "commit", "-qm", "init", date="2024-01-01T00:00:00")
    files = [
        cand(kind="file", symbol=f, file=f, line=None, details={"declares": [f"App\\{x}\\LoginController"]})
        for x, f in (("A", "app/A/LoginController.php"), ("B", "app/B/LoginController.php"))
    ]
    ev = gather(str(tmp_path), files, config_mod.Config(), laravel_app=True)
    assert all(ev[c.id]["text_ref_count"] == 0 for c in files)
    assert all(assess(c, ev[c.id], config_mod.Config()).tier == "A" for c in files)


def test_python_patterns():
    pattern, _ = patterns_for("method", "py", "src/shop/pricing.py#Cart.unused", "src/shop/pricing.py")
    rx = re.compile(pattern)
    assert (
        rx.search("cart.unused()") and rx.search('getattr(cart, "unused")') and not rx.search("unused_total")
    )
    pattern, _ = patterns_for("file", "py", "src/shop/tasks.py", "src/shop/tasks.py")
    assert re.search(pattern, 'CELERY = ["shop.tasks"]') and not re.search(pattern, "subtasks = 1")
