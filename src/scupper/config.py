"""``scupper.toml``: optional per-repository settings. Everything has a default."""

from __future__ import annotations

import tomllib
from dataclasses import asdict, dataclass, field
from fnmatch import fnmatchcase
from pathlib import Path
from typing import Any


class ConfigError(ValueError):
    pass


@dataclass
class Config:
    #: Code changed more recently than this is never tier A: it may not be wired up yet.
    min_age_days: int = 30
    #: Glob patterns matched against a candidate's symbol or file: never removed.
    keep: list[str] = field(default_factory=list)
    #: A comment with this text right above a declaration keeps it.
    keep_marker: str = "@scupper-keep"

    def kept_by(self, symbol: str, file: str) -> str | None:
        for pattern in self.keep:
            if fnmatchcase(symbol, pattern) or fnmatchcase(file, pattern):
                return pattern
        return None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> Config:
        return cls(**data)


def load(root: str | Path) -> Config:
    path = Path(root) / "scupper.toml"
    if not path.is_file():
        return Config()
    try:
        data = tomllib.loads(path.read_text())
    except tomllib.TOMLDecodeError as exc:
        raise ConfigError(f"{path}: {exc}") from None
    scan = data.get("scan") or {}
    keep = data.get("keep") or {}
    config = Config(
        min_age_days=int(scan.get("min_age_days", 30)),
        keep=[str(p) for p in keep.get("symbols") or []],
        keep_marker=str(keep.get("marker", "@scupper-keep")),
    )
    if config.min_age_days < 0:
        raise ConfigError(f"{path}: scan.min_age_days can't be negative")
    return config
