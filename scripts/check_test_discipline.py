#!/usr/bin/env python3
"""QA check: test isolation discipline.

Three ways an integration-test suite turns flaky that a linter will not catch:

  1. `std::env::set_var` on a workspace-resolving key (`HOME`,
     `XYLITOL_CONFIG_DIR`, `XYLITOL_PLUGINS_DIR`, `XYLITOL_AGENT_DIR`) leaks
     process state across tests running in parallel, so one test can read
     another's workspace.
  2. A hard-coded `/tmp/...` path is shared by every concurrent test and by
     anything else on the machine.
  3. `thread::sleep` makes a timing test depend on wall-clock scheduling instead
     of injected time.

Scope is any `tests/` directory in the workspace. Production code is out of
scope on purpose: sleeping or reading the environment is legitimate there, and a
gate that cries wolf gets switched off. Files named `lab_*` are human-run probes
and are exempt.

Usage:
  uv run scripts/check_test_discipline.py
  uv run scripts/check_test_discipline.py --check --verbose
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

WORKSPACE_ENV_KEYS = ("HOME", "XYLITOL_CONFIG_DIR", "XYLITOL_PLUGINS_DIR", "XYLITOL_AGENT_DIR")
ENV_KEY_ALT = "|".join(re.escape(key) for key in WORKSPACE_ENV_KEYS)

SET_VAR_RE = re.compile(rf"set_var\s*\(\s*\"(?:{ENV_KEY_ALT})\"")
SLEEP_RE = re.compile(r"\b(?:std::)?thread::sleep\b")
TMP_PATH_RE = re.compile(r"[\"']/tmp/")

SKIP_DIRS = frozenset({"target", "__pycache__", ".git"})


def is_lab(path: Path) -> bool:
    return path.name.startswith("lab_")


def scoped_files() -> list[Path]:
    """Every `.rs` file living under a `tests/` directory."""
    files: list[Path] = []
    for path in sorted(REPO.rglob("*.rs")):
        if SKIP_DIRS & set(path.parts):
            continue
        if "tests" not in path.relative_to(REPO).parts[:-1]:
            continue
        if is_lab(path):
            continue
        files.append(path)
    return files


def scan(path: Path) -> list[tuple[int, str]]:
    findings: list[tuple[int, str]] = []
    text = path.read_text(encoding="utf-8", errors="replace")
    for lineno, line in enumerate(text.splitlines(), 1):
        if SET_VAR_RE.search(line):
            findings.append((lineno, "mutates workspace env; inject the lookup instead"))
        if SLEEP_RE.search(line):
            findings.append((lineno, "thread::sleep in a test; inject time instead"))
        if TMP_PATH_RE.search(line):
            findings.append((lineno, "hard-coded /tmp path; use a temp dir per test"))
    return findings


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="read-only gate (the only mode)")
    parser.add_argument("--verbose", action="store_true", help="print an ok summary on success")
    args = parser.parse_args()

    files = scoped_files()
    violations: list[tuple[str, int, str]] = []
    for path in files:
        rel = path.relative_to(REPO).as_posix()
        for lineno, message in scan(path):
            violations.append((rel, lineno, message))

    if violations:
        for rel, lineno, message in violations:
            print(f"{rel}:{lineno}: {message}", file=sys.stderr)
        count = len({rel for rel, _, _ in violations})
        print(
            f"error: test-discipline gate failed: {len(violations)} violation(s) in {count} file(s)",
            file=sys.stderr,
        )
        return 1

    if args.verbose:
        print(f"ok: test isolation discipline holds in {len(files)} file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
