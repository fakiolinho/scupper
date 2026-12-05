"""Text search over the repository: Meta SCARF's "grep safety net".

Detectors resolve references through the language's semantics. Code is also
reached in ways they can't see: a class name in a config string, a file
path in a framework config, a method named in a route string, a component
loaded by a glob. If a candidate's name appears in the text of *another*
file, it isn't safe to delete without a human looking.

The search is deliberately conservative: a false hit only costs recall
(the candidate isn't removed); a missed hit could cost a broken build or a
production incident.
"""

from __future__ import annotations

import os
import re
import subprocess
from dataclasses import dataclass
from pathlib import Path

MAX_FILE_BYTES = 2_000_000
#: Never searched: lockfiles list every package; generated and vendored code isn't the project's.
SKIP_NAMES = {
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
    "composer.lock",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "pdm.lock",
}
SKIP_DIRS = {
    ".git",
    "node_modules",
    "vendor",
    ".nuxt",
    ".next",
    ".output",
    "dist",
    "build",
    "coverage",
    ".idea",
}
#: Prose: a README naming a file doesn't load it, so these aren't references.
DOC_EXT = {".md", ".mdx", ".txt", ".rst", ".adoc"}
BINARY_EXT = {
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".svgz", ".pdf", ".zip", ".gz", ".woff", ".woff2",
    ".ttf", ".eot", ".otf", ".mp4", ".mp3", ".webm", ".avif", ".jar", ".phar", ".so", ".dylib",
}  # fmt: skip


@dataclass(frozen=True)
class Hit:
    file: str
    line: int
    text: str

    def to_dict(self) -> dict:
        return {"file": self.file, "line": self.line, "text": self.text}


def _tracked_files(root: Path) -> list[str]:
    try:
        out = subprocess.run(
            ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
            cwd=root,
            capture_output=True,
            check=True,
        ).stdout
        return [f for f in out.decode(errors="replace").split("\0") if f]
    except (OSError, subprocess.CalledProcessError):
        files = []
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
            rel = Path(dirpath).relative_to(root)
            files += [str(rel / f) if str(rel) != "." else f for f in filenames]
        return files


class TextIndex:
    """Every text file of the repository, loaded once and searched many times."""

    def __init__(self, root: str | Path):
        self.root = Path(root)
        self.files: list[tuple[str, str]] = []
        for rel in _tracked_files(self.root):
            parts = Path(rel).parts
            if Path(rel).name in SKIP_NAMES or any(p in SKIP_DIRS for p in parts[:-1]):
                continue
            if Path(rel).suffix.lower() in BINARY_EXT | DOC_EXT:
                continue
            path = self.root / rel
            try:
                if not path.is_file() or path.stat().st_size > MAX_FILE_BYTES:
                    continue
                data = path.read_bytes()
            except OSError:
                continue
            if b"\0" in data[:8192]:
                continue
            self.files.append((rel, data.decode("utf-8", errors="replace")))

    def search(
        self,
        pattern: re.Pattern[str],
        prefilter: list[str],
        *,
        exclude: set[str] = frozenset(),
        suffix: str | None = None,
        limit: int = 5,
    ) -> tuple[list[Hit], int]:
        """Hits of ``pattern`` outside the ``exclude`` files: the first ``limit`` and the total count.

        ``prefilter`` are plain substrings, at least one of which every match contains,
        so most files are skipped without running the regex.
        """
        hits: list[Hit] = []
        total = 0
        for rel, text in self.files:
            if (
                rel in exclude
                or (suffix and not rel.endswith(suffix))
                or not any(p in text for p in prefilter)
            ):
                continue
            for m in pattern.finditer(text):
                total += 1
                if len(hits) < limit:
                    start = text.rfind("\n", 0, m.start()) + 1
                    end = text.find("\n", m.end())
                    line_text = text[start : end if end != -1 else len(text)].strip()
                    hits.append(Hit(rel, text.count("\n", 0, m.start()) + 1, line_text[:200]))
        return hits, total

    def line(self, rel: str, number: int) -> str | None:
        for f, text in self.files:
            if f == rel:
                lines = text.splitlines()
                return lines[number - 1] if 0 < number <= len(lines) else None
        return None

    def lines_after(self, rel: str, number: int, count: int) -> list[str]:
        for f, text in self.files:
            if f == rel:
                return text.splitlines()[number - 1 : number - 1 + count]
        return []

    def comment_above(self, rel: str, number: int) -> list[str]:
        """The comment, docblock and attribute lines directly above line ``number``."""
        for f, text in self.files:
            if f == rel:
                lines = text.splitlines()
                out: list[str] = []
                i = min(number - 2, len(lines) - 1)
                while i >= 0:
                    s = lines[i].strip()
                    if not s.startswith(("//", "#", "/*", "*", "@")):
                        break
                    out.append(s)
                    i -= 1
                return out
        return []


# ---------------------------------------------------------------- what to look for, per candidate kind

_ID = r"[\w$]"
GENERIC_STEMS = {"index", "main", "mod", "types", "type", "utils", "util", "helpers", "constants", "config"}


def word(name: str) -> str:
    return rf"(?<!{_ID}){re.escape(name)}(?!{_ID})"


def file_needles(path: str) -> list[str]:
    """How other code would name this file: its stem, and parent/stem (Sass partials without the underscore)."""
    p = Path(path)
    stem = p.stem.lstrip("_") if p.suffix in (".scss", ".sass") else p.stem
    parent = p.parent.name
    needles = []
    if stem not in GENERIC_STEMS and len(stem) >= 3:
        needles.append(stem)
    if parent:
        needles.append(f"{parent}/{stem}")
        if stem in GENERIC_STEMS:
            needles.append(parent)
    needles.append(p.name)
    return list(dict.fromkeys(needles))


def _php_class_file(declares: list[str]) -> tuple[str, list[str]] | None:
    """A PHP file's classes, named the way code names a class: by FQN, by `Namespace\\Class`,
    or by short name in a code position (`new X`, `X::`, `extends X`)."""
    alts: list[str] = []
    pre: list[str] = []
    for fqn in declares:
        parts = fqn.split("\\")
        short = parts[-1]
        for variant in (
            "\\".join(parts),
            "\\\\".join(parts),
            "\\".join(parts[-2:]) if len(parts) > 1 else None,
        ):
            if variant and variant != short:
                alts.append(rf"(?<![\w\\]){re.escape(variant)}(?!\w)")
        alts.append(
            rf"(?:\bnew\s+|\bextends\s+|\bimplements\s+|\binstanceof\s+|\buse\s+)\\?{re.escape(short)}\b"
            rf"|\b{re.escape(short)}::|['\"]{re.escape(short)}['\"@]"
        )
        pre.append(short)
    return ("|".join(alts), pre) if alts else None


def patterns_for(
    kind: str, language: str, symbol: str, file: str, details: dict | None = None
) -> tuple[str, list[str]] | None:
    """(regex, prefilter substrings) that would reveal a reference the detector missed."""
    if kind == "file" and language == "php" and (details or {}).get("declares"):
        return _php_class_file(details["declares"])
    if kind == "file" and language == "py":
        stem = Path(file).stem
        module = file.removesuffix(".py").removeprefix("src/").replace("/", ".")
        needles = [module] + ([stem] if stem not in GENERIC_STEMS and stem != "__init__" else [])
        return "|".join(rf"(?<![\w.]){re.escape(n)}(?![\w])" for n in needles), needles
    if kind == "file":
        needles = file_needles(file)
        return "|".join(rf"(?<![\w$-]){re.escape(n)}(?![\w$-])" for n in needles), needles
    if kind in ("dependency", "dev_dependency"):
        return rf"(?<![\w@/.-]){re.escape(symbol)}(?![\w-])", [symbol]
    if language == "py":
        name = symbol.split("#", 1)[-1].rsplit(".", 1)[-1]
        if kind == "method":
            return rf"\.{re.escape(name)}(?!\w)|['\"]{re.escape(name)}['\"]", [name]
        return word(name), [name]
    if language == "ts":
        name = symbol.split("#", 1)[-1]
        last = name.rsplit(".", 1)[-1]
        if "." in name:  # enum or namespace member: Colour.Old or 'Old'
            return rf"{re.escape(name)}(?!{_ID})|['\"`]{re.escape(last)}['\"`]", [name, last]
        return word(name), [name]
    # PHP members: Class::member
    member = symbol.rsplit("::", 1)[-1]
    if kind == "method":
        # `->name` without parentheses too: Eloquent relationships and accessors are read as properties.
        return (
            rf"(?:->|::)\s*{re.escape(member)}(?!\w)|['\"]{re.escape(member)}['\"]|@{re.escape(member)}['\"]",
            [member],
        )
    if kind == "property":
        name = member.lstrip("$")
        return rf"(?:->|::\$)\s*{re.escape(name)}(?!\w)|['\"]{re.escape(name)}['\"]", [name]
    # constants, enum cases, other members
    return rf"::{re.escape(member)}(?!\w)|['\"]{re.escape(member)}['\"]", [member]
