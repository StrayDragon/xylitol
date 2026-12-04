#!/usr/bin/env python3
"""QA check: every registered rstest-bdd step must be reachable from a .feature step.

Reachability is decided statically over the compiled registry dump. `cargo bdd unused`
cannot answer this: the dump is a process-start constructor, libtest never runs, so every
`used` flag stays false and the listing is the whole registry (2603 of 2603 today).

The dump (`RSTEST_BDD_DUMP_STEPS=1 <bdd-test-binary> --dump-steps`) yields keyword,
pattern, file and line per definition; patterns are matched against every step text of
the three llmanspec instances (root, crates/*/llmanspec, plugins/*/llmanspec). A
definition is dangling only when no step text matches, so keyword-type mismatches and
platform-gated scenarios never produce false positives.

Usage:
  python3 scripts/check_dangling_bdd.py [--check] [--verbose] [--registry PATH]
Exit 0 when clean; exit 1 and `file:line: keyword pattern` lines on stderr otherwise.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

STEP_KEYWORDS = ("假如", "当", "那么", "并且", "但是", "而且")
STEP_LINE = re.compile(r"^\s*(假如|当|那么|并且|但是|而且)\s+(.+?)\s*$")
PLACEHOLDER = re.compile(r"\{[A-Za-z_][A-Za-z0-9_]*(?::[A-Za-z0-9_]+)?\}")


def feature_files() -> list[Path]:
    """Every live .feature file across the three llmanspec instances."""
    roots = [REPO / "llmanspec" / "specs"]
    roots += sorted((REPO / "crates").glob("*/llmanspec/specs"))
    roots += sorted((REPO / "plugins").glob("*/llmanspec/specs"))
    files: list[Path] = []
    for base in roots:
        if base.is_dir():
            files.extend(sorted(base.rglob("*.feature")))
    return files


def collect_step_texts(files: list[Path]) -> set[str]:
    texts: set[str] = set()
    for path in files:
        for line in path.read_text(encoding="utf-8").splitlines():
            match = STEP_LINE.match(line)
            if match:
                texts.add(match.group(2))
    return texts


def bdd_binary() -> Path:
    proc = subprocess.run(
        ["cargo", "test", "--no-run", "--all-features", "--test", "bdd", "--message-format=json"],
        cwd=REPO,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        raise SystemExit("check_dangling_bdd: cannot build the bdd test target")
    binary: Path | None = None
    for line in proc.stdout.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if message.get("reason") != "compiler-artifact" or not message.get("executable"):
            continue
        if "test" in message.get("target", {}).get("kind", []):
            binary = Path(message["executable"])
    if binary is None:
        raise SystemExit("check_dangling_bdd: no bdd test executable in cargo output")
    return binary


def load_registry(path: Path | None) -> list[dict]:
    if path is not None:
        return json.loads(path.read_text(encoding="utf-8"))["steps"]
    env = dict(os.environ, RSTEST_BDD_DUMP_STEPS="1")
    proc = subprocess.run(
        [str(bdd_binary()), "--dump-steps"],
        cwd=REPO,
        capture_output=True,
        text=True,
        env=env,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        raise SystemExit("check_dangling_bdd: step registry dump failed")
    return json.loads(proc.stdout).get("steps", [])


def pattern_regex(pattern: str) -> re.Pattern[str]:
    parts: list[str] = []
    cursor = 0
    for match in PLACEHOLDER.finditer(pattern):
        parts.append(re.escape(pattern[cursor : match.start()]))
        parts.append(".*?")
        cursor = match.end()
    parts.append(re.escape(pattern[cursor:]))
    return re.compile("^" + "".join(parts) + "$")


def dangling(steps: list[dict], texts: set[str]) -> list[dict]:
    literal = [step for step in steps if "{" not in step["pattern"]]
    templated = [step for step in steps if "{" in step["pattern"]]
    found = [step for step in literal if step["pattern"] not in texts]
    for step in templated:
        regex = pattern_regex(step["pattern"])
        if not any(regex.match(text) for text in texts):
            found.append(step)
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="exit 1 when a definition is dangling")
    parser.add_argument("--verbose", action="store_true", help="print counts on success")
    parser.add_argument("--registry", type=Path, help="reuse an existing registry JSON dump")
    args = parser.parse_args()

    steps = load_registry(args.registry)
    texts = collect_step_texts(feature_files())
    found = dangling(steps, texts)

    if found:
        for step in sorted(found, key=lambda item: (item["file"], item["line"])):
            sys.stderr.write(f"{step['file']}:{step['line']}: {step['keyword']} '{step['pattern']}'\n")
        sys.stderr.write(f"dangling step definitions: {len(found)} of {len(steps)}\n")
        return 1 if args.check else 0
    if args.verbose:
        print(f"ok: {len(steps)} step definitions reachable from {len(texts)} feature step texts")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
