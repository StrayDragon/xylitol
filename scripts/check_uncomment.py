#!/usr/bin/env python3
"""QA gate: comments that only restate the code (read-only).

Runs `uncomment --check` with `--changed-lines` against a base ref, so it only
judges comments this branch added — pre-existing comments are not reported, and
the tree is never rewritten.

Keep a comment that carries a reason by putting `~keep` on the line above it.

Skip: XYLITOL_SKIP_UNCOMMENT=1
Base ref: UNCOMMENT_BASE, else origin/HEAD, else main, else HEAD~1.

Usage:
  uv run scripts/check_uncomment.py --check
  uv run scripts/check_uncomment.py --check --verbose
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

SCAN_PATHS = (
    "crates",
    "scripts",
    "app",
    "llmanspec",
    "Cargo.toml",
    "justfile",
    "AGENTS.md",
    "README.md",
)


def resolve_base() -> str:
    if env := os.environ.get("UNCOMMENT_BASE"):
        return env
    for candidate in ("origin/HEAD", "origin/main", "main"):
        result = subprocess.run(
            ["git", "rev-parse", "--verify", candidate],
            cwd=REPO,
            capture_output=True,
            text=True,
        )
        if result.returncode == 0:
            return candidate
    return "HEAD~1"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="read-only gate (the only mode)")
    parser.add_argument("--verbose", action="store_true", help="print an ok summary on success")
    args = parser.parse_args()

    if os.environ.get("XYLITOL_SKIP_UNCOMMENT") == "1":
        print("check_uncomment: skipped (XYLITOL_SKIP_UNCOMMENT=1)")
        return 0

    if shutil.which("uncomment") is None:
        print(
            "error: uncomment not on PATH (install: cargo install uncomment)",
            file=sys.stderr,
        )
        return 1

    base = resolve_base()
    cmd = [
        "uncomment",
        "--check",
        "--changed-lines",
        "--changed-only",
        "--base",
        base,
        *SCAN_PATHS,
    ]
    code = subprocess.run(cmd, cwd=REPO).returncode
    if code != 0:
        return code

    if args.verbose:
        print(f"ok: no restating comments on changed lines (base={base})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
