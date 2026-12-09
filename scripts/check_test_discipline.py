#!/usr/bin/env python3
"""QA check: test isolation discipline (read-only gate).

Case: `f814a7df` — BDD boot steps wrote `HOME` / `XYLITOL_CONFIG_DIR` /
`XYLITOL_PLUGINS_DIR` with `std::env::set_var` before booting. Under
`--test-threads=64` a boot could read another test's workspace and resolve a
foreign plugin bin dir (empty tool registry). The fix injected an `EnvLookup`
closure into `BootOptions` instead of touching process state.

Case: `c3373` — pointer / recovery tests depended on the wall-clock render
throttle and flaked when the host was loaded. Timing tests must drive time
through the injected `Clock` (`MockClock` / `Instant`), not `thread::sleep`.

Rules:
  1. Test code must not mutate the workspace-resolving process environment:
     `std::env::set_var` / `set_var` on `HOME`, `XYLITOL_CONFIG_DIR`,
     `XYLITOL_PLUGINS_DIR`, `XYLITOL_AGENT_DIR`. Scope: `tests/**/*.rs` and
     `crates/*/tests/**/*.rs`. `lab_*` files are human-run probes and exempt.
  2. Timing tests under `crates/*/tests/**/*.rs` must not use
     `std::thread::sleep`; inject `MockClock` / `Instant` or use
     `#[tokio::test(start_paused = true)]`. `lab_*` files exempt (they may wait
     on a real process).

Usage:
  python3 scripts/check_test_discipline.py [--check] [--verbose]
Exit 0 when clean; exit 1 and `file:line: message` lines on stderr otherwise.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

WORKSPACE_ENV_KEYS = ("HOME", "XYLITOL_CONFIG_DIR", "XYLITOL_PLUGINS_DIR", "XYLITOL_AGENT_DIR")
ENV_KEY_ALT = "|".join(re.escape(key) for key in WORKSPACE_ENV_KEYS)
SET_VAR_RE = re.compile(rf"set_var\s*\(\s*\"(?:{ENV_KEY_ALT})\"")
SLEEP_RE = re.compile(r"\bthread::sleep\b|\bstd::thread::sleep\b")

ENV_SCOPE_DIRS = (Path("tests"),)
SLEEP_SCOPE_GLOB = "crates/*/tests"


def _is_lab(path: Path) -> bool:
    return path.name.startswith("lab_")


def _iter_rs(root: Path) -> list[Path]:
    out: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if d not in {"target", ".git", "__pycache__"})
        out.extend(Path(dirpath) / name for name in sorted(filenames) if name.endswith(".rs"))
    return out


def _scoped_files() -> list[tuple[Path, bool, bool]]:
    """Return (path, check_env, check_sleep) for every scoped file."""
    seen: dict[Path, list[bool]] = {}

    def add(path: Path, env: bool, sleep: bool) -> None:
        flags = seen.setdefault(path.resolve(), [False, False])
        flags[0] = flags[0] or env
        flags[1] = flags[1] or sleep

    for rel in ENV_SCOPE_DIRS:
        for path in _iter_rs(REPO / rel):
            if not _is_lab(path):
                add(path, True, False)
    for crate_tests in REPO.glob(SLEEP_SCOPE_GLOB):
        for path in _iter_rs(crate_tests):
            if not _is_lab(path):
                add(path, True, True)
    return [(path, env, sleep) for path, (env, sleep) in sorted(seen.items())]


def scan(path: Path, check_env: bool, check_sleep: bool) -> list[tuple[int, str]]:
    findings: list[tuple[int, str]] = []
    for lineno, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
        if check_env and SET_VAR_RE.search(line):
            findings.append(
                (lineno, "mutates workspace env with set_var; inject EnvLookup instead")
            )
        if check_sleep and SLEEP_RE.search(line):
            findings.append(
                (lineno, "thread::sleep in a timing test; inject MockClock / Instant instead")
            )
    return findings


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="read-only gate (the only mode; accepted for qa-check-scripts)",
    )
    parser.add_argument("--verbose", action="store_true", help="print an ok summary on success")
    args = parser.parse_args()

    violations: list[tuple[str, int, str]] = []
    files = _scoped_files()
    for path, check_env, check_sleep in files:
        rel = path.relative_to(REPO).as_posix()
        for lineno, message in scan(path, check_env, check_sleep):
            violations.append((rel, lineno, message))

    if violations:
        for rel, lineno, message in violations:
            print(f"{rel}:{lineno}: {message}", file=sys.stderr)
        print(
            f"error: test-discipline gate failed: {len(violations)} violation(s) "
            f"in {len({rel for rel, _, _ in violations})} file(s)",
            file=sys.stderr,
        )
        return 1

    if args.verbose:
        print(f"ok: test isolation discipline holds in {len(files)} file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
