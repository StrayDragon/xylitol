#!/usr/bin/env python3
"""QA check: AGENTS.md / skill text hygiene and size budgets (read-only gate).

Case: instruction files grew back into README-style prose. This gate keeps the
stable-boundary contract mechanical: no emoji, and hard byte budgets so a new
paragraph must displace something or justify a budget change in review.

Rules:
  1. Emoji are banned in `AGENTS.md` and repo-owned skill markdown
     (`.agents/skills/**`), excluding the externally locked `langfuse/` and
     llman-sdd-managed skill directories (`llman-sdd-*`).
  2. Math and special symbols are banned in the same files: plus-minus,
     multiplication, division, ellipsis, arrows, mathematical operators and
     circled alphanumerics. Use the corresponding words instead.
  3. Budgets: root `AGENTS.md` <= 8192 bytes; any other `AGENTS.md` <= 24576
     bytes; any repo-owned skill markdown <= 8192 bytes.
     `langfuse/` and `llman-sdd-*` skills are exempt.
  4. In `AGENTS.md`, a llman-sdd-managed block from
     `<!-- LLMANSPEC:START -->` through `<!-- LLMANSPEC:END -->` (markers
     included) is exempt from rules 1-3, and the budget counts only text
     outside managed blocks. Only complete, correctly ordered marker pairs
     qualify; incomplete or reversed markers check the whole file.

Usage:
  python3 scripts/check_agents_hygiene.py [--check] [--verbose]
Exit 0 when clean; exit 1 and `file: message` lines on stderr otherwise.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

EMOJI_RE = re.compile(
    "[\U0001F000-\U0001FAFF\U00002600-\U000027BF\U0001F1E6-\U0001F1FF\U00002B00-\U00002BFF]"
)
SPECIAL_SYMBOL_RE = re.compile(
    "[\u00b1\u00d7\u00f7\u2026\u2190-\u21ff\u2200-\u22ff\u2460-\u24ff]"
)
EXTERNAL_SKILL_DIRS = ("langfuse",)
LLMANSPEC_START = "<!-- LLMANSPEC:START -->"
LLMANSPEC_END = "<!-- LLMANSPEC:END -->"

ROOT_BUDGET = 8192
AGENTS_BUDGET = 24576
SKILL_BUDGET = 8192


def _is_excluded_skill(rel: str) -> bool:
    parts = rel.split("/")
    if parts[:2] != [".agents", "skills"] or len(parts) < 3:
        return False
    name = parts[2]
    return name in EXTERNAL_SKILL_DIRS or name.startswith("llman-sdd-")


def _llmanspec_block_ranges(lines: list[str]) -> list[tuple[int, int]] | None:
    """Return inclusive line ranges of managed blocks, or None if not well paired."""
    ranges: list[tuple[int, int]] = []
    start: int | None = None
    for index, raw in enumerate(lines):
        marker = raw.strip()
        if marker == LLMANSPEC_START:
            if start is not None:
                return None
            start = index
        elif marker == LLMANSPEC_END:
            if start is None:
                return None
            ranges.append((start, index))
            start = None
    if start is not None or not ranges:
        return None
    return ranges


def _scoped_files() -> list[tuple[Path, int]]:
    out: dict[Path, int] = {}
    for path in REPO.rglob("AGENTS.md"):
        rel = path.relative_to(REPO).as_posix()
        if rel.startswith(("target/", ".git/")):
            continue
        out[path.resolve()] = ROOT_BUDGET if rel == "AGENTS.md" else AGENTS_BUDGET
    skills = REPO / ".agents" / "skills"
    if skills.is_dir():
        for path in skills.rglob("*.md"):
            rel = path.relative_to(REPO).as_posix()
            if _is_excluded_skill(rel):
                continue
            out[path.resolve()] = SKILL_BUDGET
    return sorted(out.items())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="read-only gate (the only mode; accepted for qa-check-scripts)",
    )
    parser.add_argument("--verbose", action="store_true", help="print an ok summary on success")
    args = parser.parse_args()

    violations: list[str] = []
    files = _scoped_files()
    for path, budget in files:
        rel = path.relative_to(REPO).as_posix()
        text = path.read_text(encoding="utf-8", errors="replace")
        raw_lines = text.splitlines(keepends=True)
        excluded: set[int] = set()
        if path.name == "AGENTS.md":
            ranges = _llmanspec_block_ranges(raw_lines)
            if ranges is not None:
                for start, end in ranges:
                    excluded.update(range(start, end + 1))
        checked_text = "".join(
            line for index, line in enumerate(raw_lines) if index not in excluded
        )
        size = len(checked_text.encode("utf-8"))
        if size > budget:
            violations.append(f"{rel}: {size} bytes exceeds budget {budget}")
        for lineno, line in enumerate(raw_lines, 1):
            if lineno - 1 in excluded:
                continue
            line = line.rstrip("\r\n")
            match = EMOJI_RE.search(line)
            if match:
                violations.append(f"{rel}:{lineno}: emoji {match.group(0)!r} banned")
            for match in SPECIAL_SYMBOL_RE.finditer(line):
                violations.append(
                    f"{rel}:{lineno}: special symbol "
                    f"U+{ord(match.group(0)):04X} {match.group(0)!r} banned"
                )

    if violations:
        for message in violations:
            print(message, file=sys.stderr)
        print(
            f"error: agents hygiene gate failed: {len(violations)} violation(s)",
            file=sys.stderr,
        )
        return 1

    if args.verbose:
        print(
            f"ok: {len(files)} instruction file(s) within budget, "
            "no emoji or banned special symbols"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
