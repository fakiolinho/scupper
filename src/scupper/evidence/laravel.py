"""Laravel wiring that PHP static analysis can't always resolve.

Routes written as ``'BrandsController@index'`` get their namespace from
``RouteServiceProvider::$namespace`` and route groups at runtime, so
shipmonk can't tell which class they mean and reports the action as dead.
We match by short class name instead: a route naming ``BrandsController``
marks ``index`` as used on *every* class of that name. That's deliberately
conservative: it can only keep code, never delete it.
"""

from __future__ import annotations

import re
from collections import defaultdict
from pathlib import Path

RESOURCE_METHODS = ("index", "create", "store", "show", "edit", "update", "destroy")
WILDCARD = "*"

_CLASS = r"\\?((?:\w+\\)*\w+)"
_STRING_ACTION = re.compile(r"['\"]" + _CLASS + r"@(\w+)['\"]")
_ARRAY_ACTION = re.compile(r"\[\s*" + _CLASS + r"::class\s*,\s*['\"](\w+)['\"]\s*\]")
_RESOURCE = re.compile(
    r"(?:resource|apiResource|resources|apiResources)\s*\(\s*['\"][^'\"]*['\"]\s*,\s*(?:['\"]"
    + _CLASS
    + r"['\"]|"
    + _CLASS
    + r"::class)"
)
_RESOURCE_MAP = re.compile(r"['\"][^'\"]+['\"]\s*=>\s*(?:['\"]" + _CLASS + r"['\"]|" + _CLASS + r"::class)")
_CONTROLLER_GROUP = re.compile(r"controller\s*\(\s*(?:['\"]" + _CLASS + r"['\"]|" + _CLASS + r"::class)\s*\)")
_INVOKABLE = re.compile(r"Route::\w+\s*\(\s*['\"][^'\"]*['\"]\s*,\s*" + _CLASS + r"::class\s*\)")


def _short(name: str) -> str:
    return name.rsplit("\\", 1)[-1]


def route_usages(root: str | Path) -> dict[tuple[str, str], list[str]]:
    """(short class name, method or "*") -> where routes use it, like ``routes/api.php:79``."""
    root = Path(root)
    used: dict[tuple[str, str], list[str]] = defaultdict(list)
    files = sorted((root / "routes").rglob("*.php")) if (root / "routes").is_dir() else []
    for path in files:
        rel = str(path.relative_to(root))
        for n, line in enumerate(path.read_text(errors="replace").splitlines(), 1):
            where = f"{rel}:{n}"
            for m in _STRING_ACTION.finditer(line):
                used[(_short(m.group(1)), m.group(2))].append(where)
            for m in _ARRAY_ACTION.finditer(line):
                used[(_short(m.group(1)), m.group(2))].append(where)
            for m in _RESOURCE.finditer(line):
                cls = _short(m.group(1) or m.group(2))
                for method in ("__construct", *RESOURCE_METHODS):
                    used[(cls, method)].append(where)
            if "resources" in line.lower():
                for m in _RESOURCE_MAP.finditer(line):
                    cls = _short(m.group(1) or m.group(2))
                    for method in ("__construct", *RESOURCE_METHODS):
                        used[(cls, method)].append(where)
            for m in _CONTROLLER_GROUP.finditer(line):
                used[(_short(m.group(1) or m.group(2)), WILDCARD)].append(where)
            for m in _INVOKABLE.finditer(line):
                used[(_short(m.group(1)), "__invoke")].append(where)
    return dict(used)


def routed(symbol: str, usages: dict[tuple[str, str], list[str]]) -> list[str]:
    """Route lines that use ``Class::method``, matched by short class name."""
    if "::" not in symbol:
        return []
    cls, method = symbol.rsplit("::", 1)
    short = _short(cls)
    return usages.get((short, method), []) + usages.get((short, WILDCARD), [])


# ---------------------------------------------------------------- conventions

#: Properties Laravel reads by name (often via property_exists or the base
#: class), so a subclass declaring one is wiring, not dead code.
CONVENTION_PROPERTIES = frozenset(
    [
        "redirectTo",
        "casts",
        "dates",
        "fillable",
        "guarded",
        "hidden",
        "visible",
        "appends",
        "with",
        "withCount",
        "table",
        "primaryKey",
        "keyType",
        "incrementing",
        "timestamps",
        "connection",
        "perPage",
        "touches",
        "dispatchesEvents",
        "observables",
        "dateFormat",
        "signature",
        "description",
        "name",
        "middleware",
        "middlewareGroups",
        "middlewareAliases",
        "routeMiddleware",
        "listen",
        "subscribe",
        "policies",
        "commands",
        "tries",
        "timeout",
        "queue",
        "backoff",
        "maxExceptions",
        "afterCommit",
        "deleteWhenMissingModels",
        "failOnTimeout",
        "namespace",
        "model",
        "rules",
        "messages",
        "stopOnFirstFailure",
        "redirect",
        "redirectRoute",
        "redirectAction",
        "errorBag",
        "dontReport",
        "dontFlash",
        "levels",
        "except",
        "addHttpCookie",
        "bootstrappers",
    ]
)
_CONVENTION_METHODS = (
    (re.compile(r"^(?:boot|initialize)[A-Z]\w*$"), "Eloquent calls boot<Trait>/initialize<Trait> by name"),
    (re.compile(r"^scope[A-Z]\w*$"), "Eloquent local scope, called without its `scope` prefix"),
    (re.compile(r"^[gs]et[A-Z]\w*Attribute$"), "Eloquent accessor/mutator, called by attribute name"),
)


def convention(kind: str, symbol: str) -> str | None:
    """Why Laravel uses this member by naming convention, or None."""
    member = symbol.rsplit("::", 1)[-1]
    if kind == "property" and member.lstrip("$") in CONVENTION_PROPERTIES:
        return f"Laravel reads `{member}` by name"
    if kind == "method":
        for pattern, why in _CONVENTION_METHODS:
            if pattern.match(member):
                return why
    return None
