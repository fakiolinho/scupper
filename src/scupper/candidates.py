"""The candidate model: one piece of possibly-dead code, as a detector reported it.

Every detector's output is normalised into ``Candidate`` objects so the later
stages (evidence, tiers, change sets) never see detector-specific formats.
"""

from __future__ import annotations

import hashlib
from dataclasses import asdict, dataclass, field
from typing import Any, Literal

Language = Literal["ts", "php", "py"]

#: What kind of code a candidate is. Order is the display order.
KINDS = (
    "file",
    "class",
    "function",
    "variable",
    "export",
    "type",
    "method",
    "property",
    "constant",
    "enum_member",
    "class_member",
    "dependency",
    "dev_dependency",
)


@dataclass(frozen=True)
class Candidate:
    """Code a detector says is unused. Not yet evidence that it's safe to delete."""

    language: Language
    kind: str
    #: What is unused: a file path, ``module#export``, ``Class::method``, a package name.
    symbol: str
    #: Repository-relative path of the file that holds it.
    file: str
    line: int | None
    #: Which tool reported it, e.g. ``knip`` or ``shipmonk``.
    detector: str
    #: The detector's own words, for the evidence table.
    reason: str
    #: Extra detector data worth keeping (identifier, column, ...).
    details: dict[str, Any] = field(default_factory=dict, compare=False)

    def __post_init__(self) -> None:
        if self.kind not in KINDS:
            raise ValueError(f"unknown candidate kind {self.kind!r}")

    @property
    def id(self) -> str:
        """Stable across runs as long as the code doesn't move to another file."""
        key = "\0".join((self.language, self.kind, self.file, self.symbol))
        return hashlib.sha1(key.encode()).hexdigest()[:12]

    def to_dict(self) -> dict[str, Any]:
        return {"id": self.id, **asdict(self)}

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> Candidate:
        data = {k: v for k, v in data.items() if k != "id"}
        return cls(**data)


def sort_key(c: Candidate) -> tuple[int, str, int, str]:
    return (KINDS.index(c.kind), c.file, c.line or 0, c.symbol)
