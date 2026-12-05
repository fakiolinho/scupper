"""Git history: how old a candidate is and who last touched it.

Fresh code is often "not wired up yet", so it's never removed automatically.
The last author is who to ask, when CODEOWNERS doesn't say.
"""

from __future__ import annotations

import subprocess
import time
from dataclasses import dataclass
from pathlib import Path


@dataclass
class Age:
    last_changed: int | None  # unix seconds
    author: str | None
    uncommitted: bool = False

    def days(self, now: float | None = None) -> int | None:
        if self.uncommitted:
            return 0
        if self.last_changed is None:
            return None
        return int(((now or time.time()) - self.last_changed) // 86400)

    def to_dict(self, now: float | None = None) -> dict:
        return {
            "last_changed": self.last_changed,
            "age_days": self.days(now),
            "author": self.author,
            "uncommitted": self.uncommitted,
        }


class GitHistory:
    def __init__(self, root: str | Path):
        self.root = Path(root)
        self.available = self._git(["rev-parse", "--is-inside-work-tree"]) == "true"
        self._file_cache: dict[str, Age] = {}
        self.dirty: set[str] = set()
        if self.available:
            status = self._git(["status", "--porcelain", "--untracked-files=all"]) or ""
            for line in status.splitlines():
                path = line[3:].split(" -> ")[-1].strip('"')
                self.dirty.add(path)

    def _git(self, args: list[str]) -> str | None:
        try:
            p = subprocess.run(["git", *args], cwd=self.root, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            return None
        # rstrip only: `git status --porcelain` lines start with a significant space.
        return p.stdout.rstrip("\n") if p.returncode == 0 else None

    def of_file(self, rel: str) -> Age:
        if rel in self._file_cache:
            return self._file_cache[rel]
        if not self.available:
            age = Age(None, None)
        elif rel in self.dirty:
            age = Age(None, None, uncommitted=True)
        else:
            out = (self._git(["log", "-1", "--format=%ct%x09%an", "--", rel]) or "").strip()
            if out:
                ts, _, author = out.partition("\t")
                age = Age(int(ts), author or None)
            else:
                age = Age(None, None, uncommitted=True)
        self._file_cache[rel] = age
        return age

    def of_line(self, rel: str, line: int) -> Age:
        """When the declaration line last changed (git blame), falling back to the file."""
        if not self.available or rel in self.dirty:
            return self.of_file(rel)
        out = self._git(["blame", "--porcelain", "-L", f"{line},{line}", "--", rel])
        if not out:
            return self.of_file(rel)
        ts = author = None
        for row in out.splitlines():
            if row.startswith("committer-time "):
                ts = int(row.split(" ", 1)[1])
            elif row.startswith("author "):
                author = row.split(" ", 1)[1]
        if ts is None:
            return self.of_file(rel)
        return Age(ts, author)
