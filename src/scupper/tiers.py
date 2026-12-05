"""Confidence tiers: how sure we are that a candidate is safe to remove.

- **A**: no references of any kind, not framework-wired, old enough. Safe to plan automatically.
- **B**: probably dead, but a person must answer one question first (the reasons say which).
- **C**: keep. Something references it, or it isn't the kind of code we remove.

A candidate gets the lowest tier any rule gives it. Rules only ever lower
a tier: evidence can make us less sure, never more sure than "no references".
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Any

from .candidates import Candidate
from .config import Config

TIERS = ("A", "B", "C")
NON_CODE_SUFFIXES = (".scss", ".sass", ".less", ".css", ".json", ".md", ".html", ".svg", ".yml", ".yaml")

#: Files tools run or load by convention, never by import: test runners, build and lint configs.
_TEST_FILE = re.compile(
    r"(^|/)(__tests__|__mocks__|tests?|e2e|cypress|spec)/|\.(spec|test|e2e|cy)\.[cm]?[jt]sx?$"
)
_TOOL_CONFIG = re.compile(
    r"(^|/)(\.[\w.-]*rc(\.[cm]?[jt]s|\.json|\.ya?ml)?|[\w.-]+\.config\.[cm]?[jt]s|jest\.\w+\.[cm]?js)$"
)
_TEST_HELPER = re.compile(r"\.(mock|stub|fixture)s?\.[cm]?[jt]sx?$|(^|/)(mocks?|fixtures?|stubs?)/")
#: Packages that tools load by name (plugins, presets, loaders, polyfills, git hooks).
_TOOLING_PACKAGE = re.compile(
    r"^(@vue/cli-plugin-|vue-cli-plugin-|@nuxt/|@nuxtjs/|eslint-config-|eslint-plugin-|@typescript-eslint/"
    r"|babel-preset-|@babel/preset-|babel-plugin-|@babel/plugin-|postcss-|stylelint-|prettier-plugin-"
    r"|@types/|webpack-|tailwindcss|autoprefixer$|core-js$|regenerator-runtime$|husky$|lint-staged$)"
    r"|-loader$|-plugin$|-preset$"
)


@dataclass
class Assessment:
    tier: str
    #: Why it isn't tier A (empty for tier A).
    reasons: list[str]

    def to_dict(self) -> dict[str, Any]:
        return {"tier": self.tier, "reasons": self.reasons}


def assess(c: Candidate, ev: dict[str, Any], config: Config) -> Assessment:
    keep: list[str] = []
    ask: list[str] = []

    # ---- C: keep
    if ev.get("keep"):
        keep.append(f"kept by {ev['keep']}")
    if ev.get("framework_convention"):
        keep.append(f"framework convention: {ev['framework_convention']}")
    if refs := ev.get("vendor_refs"):
        keep.append(f"an installed package uses it by name: {refs[0]}")
    if ev.get("routes"):
        keep.append(f"used by a route: {ev['routes'][0]}")
    if n := ev.get("text_ref_count"):
        first = ev["text_refs"][0]
        keep.append(f"named in {n} other place{'s' if n > 1 else ''}, e.g. {first['file']}:{first['line']}")
    member = c.symbol.rsplit("::", 1)[-1] if c.language == "php" else ""
    if member.startswith("__") and member != "__construct":
        keep.append(f"`{member}` is a magic method PHP calls implicitly")
    if c.kind == "file" and _TEST_FILE.search(c.file):
        keep.append("test file: test runners run it by name, nothing imports it")
    elif c.kind == "file" and _TOOL_CONFIG.search(c.file):
        keep.append("tool config file: build and lint tools load it by name")
    if c.kind in ("dependency", "dev_dependency") and _TOOLING_PACKAGE.search(c.symbol):
        keep.append(f"`{c.symbol}` looks like a plugin, preset, loader or polyfill that tools load by name")
    if c.details.get("identifier") == "shipmonk.deadProperty.neverWritten":
        keep.append("read but never written: a bug to look at, not dead code")

    # ---- B: ask a person
    age = ev.get("age") or {}
    if age.get("no_git"):
        ask.append("no git history, so its age is unknown")
    elif age.get("uncommitted"):
        ask.append("has uncommitted changes")
    elif age.get("age_days") is not None and age["age_days"] < config.min_age_days:
        ask.append(f"changed {age['age_days']} days ago: it may not be wired up yet")
    if c.kind == "enum_member":
        ask.append("enum values can be stored in databases or sent to other systems")
    if "excluded by tests" in c.reason:
        ask.append("only tests use it: removing it means removing those tests")
    if gaps := c.details.get("analysis_errors_in_file"):
        ask.append(f"PHPStan couldn't fully analyse this file ({gaps} error{'s' if gaps > 1 else ''})")
    if c.language == "php" and c.kind == "method":
        if ev.get("in_interface"):
            ask.append("interface method: every implementation would have to change too")
        if ev.get("eloquent_relation"):
            ask.append(
                "Eloquent relationship: requests can load it by name (`with`, `include`) "
                "and JSON exposes it in snake_case to other apps"
            )
        if member == "__construct":
            ask.append("an unused constructor usually means the whole class is unused")
        if "\\Http\\Controllers\\" in c.symbol and not ev.get("routes"):
            ask.append("controller action with no route found: is it routed somewhere we can't see?")
    if err := c.details.get("detector_error"):
        ask.append(f"the detector hit an error, so it may have missed entry points: {err}")
    if c.kind in ("dependency", "dev_dependency"):
        if c.details.get("only_dead_code"):
            ask.append("only dead code uses it: remove it together with that code")
        ask.append("tools can load packages by name; check the build and CI scripts before removing it")
    if overrides := c.details.get("overrides"):
        ask.append(f"it implements or overrides `{overrides[0]}`: remove them together, or neither")
    if c.details.get("parse_errors"):
        ask.append("the file has syntax the parser couldn't read, so the analysis may be incomplete")
    if c.kind == "file" and _TEST_HELPER.search(c.file):
        ask.append("looks like a test helper: tests may load it by path or through mocking")
    if c.kind == "file" and c.file.endswith(NON_CODE_SUFFIXES):
        ask.append("stylesheets and data files can be loaded by path at runtime")

    if keep:
        return Assessment("C", keep + ask)
    if ask:
        return Assessment("B", ask)
    return Assessment("A", [])
