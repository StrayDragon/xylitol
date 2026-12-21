#!/usr/bin/env python3
"""QA check: verification commands converge on the justfile (read-only gate).

Case: `just qa` / `just qa-quick` are the single verification entry, yet CI
workflows, llmanspec harness configs and package justfiles had grown their own
`cargo test` / `nextest` / `clippy` / `doc` invocations. Each copy drifts on its
own: a flag fixed in the root recipe stayed wrong in the workflow, and the
`--test-threads=1` the PTY E2E needs existed only in YAML.

Scope is executable surfaces only — workflows, llmanspec configs and
package-level justfiles. Prose (AGENTS.md, skills, .feature files) may describe
commands and is out of scope.

Rules:
  1. `.github/workflows/*.yaml` `run:` blocks must not invoke cargo test /
     nextest / clippy / doc directly; call a `just` recipe instead.
  2. `llmanspec/config.yaml` `check_command` / `check_dangling_bdd_command`
     (all instances) must call `just`.
  3. Package justfiles other than the root must not run the workspace-wide
     verification commands (build/test/lint) — those belong to the root.

Usage:
  uv run scripts/check_command_convergence.py --check
  uv run scripts/check_command_convergence.py --check --verbose
Exit 0 when clean; exit 1 and `file:line: message` lines on stderr otherwise.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# ~keep 门禁白名单：只认根 justfile 拥有的验证命令。
CARGO_VERIFY = re.compile(r"\bcargo\s+(test|nextest|clippy|doc)\b")
CARGO_BUILD = re.compile(r"\bcargo\s+build\b")

HARNESS_KEYS = ("check_command", "check_dangling_bdd_command")

# ~keep 包级 justfile 不得重述 workspace 级验证。
ROOT_ONLY_IN_PACKAGE_JUSTFILE = re.compile(
    r"\bcargo\s+(test|nextest|clippy)\s+[^\n]*--workspace\b"
)

# ~keep 仓库 Python 工具统一由 uv 提供解释器；裸 python3 会漂移到系统版本。
BARE_PYTHON_ON_REPO_SCRIPT = re.compile(
    r"\bpython3?(?:\.\d+)?\s+(?:-c\s+)?[\"']?(?:\./)?(?:scripts|tests/support|plugins/[^\s\"']+/tests/support)/\S*\.py"
)
UV_PYTHON = re.compile(r"\buv\s+run\b")


def workflow_run_blocks(text: str) -> list[tuple[int, str]]:
    """Yield (line_number, line) for lines inside `run:` scalars."""
    out: list[tuple[int, str]] = []
    in_run = False
    run_indent = 0
    for index, raw in enumerate(text.splitlines(), 1):
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip())
        if in_run:
            if indent > run_indent:
                out.append((index, raw))
                continue
            in_run = False
        match = re.match(r"^\s*(?:-\s+)?run:\s*(\S.*)?$", raw)
        if match:
            inline = match.group(1)
            if inline and inline not in ("|", ">", "|-", ">-"):
                out.append((index, inline))
            else:
                in_run = True
                run_indent = indent
    return out


def check_workflows(errors: list[str]) -> None:
    for path in sorted((REPO / ".github" / "workflows").glob("*.yaml")):
        rel = path.relative_to(REPO).as_posix()
        text = path.read_text(encoding="utf-8")
        for lineno, line in workflow_run_blocks(text):
            code = line.split("#", 1)[0]
            for pattern, label in (
                (CARGO_VERIFY, "cargo test/nextest/clippy/doc"),
                (CARGO_BUILD, "cargo build"),
            ):
                if pattern.search(code):
                    errors.append(
                        f"{rel}:{lineno}: {label} belongs in a just recipe; call `just <recipe>`"
                    )
            if BARE_PYTHON_ON_REPO_SCRIPT.search(code) and not UV_PYTHON.search(code):
                errors.append(
                    f"{rel}:{lineno}: repo python tooling runs through `uv run`, not a bare python3"
                )


def check_justfile_python(errors: list[str]) -> None:
    path = REPO / "justfile"
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        code = raw.split("#", 1)[0]
        if BARE_PYTHON_ON_REPO_SCRIPT.search(code) and not UV_PYTHON.search(code):
            errors.append(
                f"justfile:{lineno}: repo python tooling runs through `uv run`, not a bare python3"
            )


def check_harness_configs(errors: list[str]) -> None:
    paths = [REPO / "llmanspec" / "config.yaml"]
    paths += sorted((REPO / "crates").glob("*/llmanspec/config.yaml"))
    paths += sorted((REPO / "plugins").glob("*/llmanspec/config.yaml"))
    for path in paths:
        if not path.is_file():
            continue
        rel = path.relative_to(REPO).as_posix()
        for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            line = raw.split("#", 1)[0]
            for key in HARNESS_KEYS:
                if not re.match(rf"^\s*{key}\s*:", line):
                    continue
                value = line.split(":", 1)[1]
                if "just" not in value:
                    errors.append(
                        f"{rel}:{lineno}: {key} must call a `just` recipe, got {value.strip()!r}"
                    )


def check_package_justfiles(errors: list[str]) -> None:
    for path in sorted(REPO.rglob("justfile")):
        if path.parent == REPO:
            continue
        if any(part in ("target", ".git") for part in path.parts):
            continue
        rel = path.relative_to(REPO).as_posix()
        for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            code = raw.split("#", 1)[0]
            if ROOT_ONLY_IN_PACKAGE_JUSTFILE.search(code):
                errors.append(
                    f"{rel}:{lineno}: workspace-wide verification belongs to the root justfile"
                )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="non-mutating gate (default)")
    parser.add_argument("--verbose", action="store_true", help="print ok summary on success")
    args = parser.parse_args()

    errors: list[str] = []
    check_workflows(errors)
    check_harness_configs(errors)
    check_package_justfiles(errors)
    check_justfile_python(errors)

    if errors:
        for message in errors:
            print(message, file=sys.stderr)
        print(
            f"error: command convergence gate failed: {len(errors)} violation(s)",
            file=sys.stderr,
        )
        return 1
    if args.verbose:
        print(
            "ok: verification commands converge on the justfile "
            "(workflows / harness / package justfiles / uv python)"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
