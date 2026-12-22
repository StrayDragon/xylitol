#!/usr/bin/env python3
"""Run the workspace tests for crates touched by the current diff.

Inner-loop helper, not a gate: `just qa` stays the authoritative matrix. A
root-level change (manifest, toolchain, scripts, specs, CI) is reported rather
than auto-escalated, because the caller decides when to pay for the full run.

Usage:
  uv run scripts/dev_test_changed.py
  uv run scripts/dev_test_changed.py --print
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# ~keep
# A change here can move every crate, so a package subset proves nothing.
FULL_FALLBACK_PREFIXES = (
    "scripts/",
    "llmanspec/",
    ".github/",
    ".cargo/",
    ".config/",
    "app/",
)
FULL_FALLBACK_FILES = {
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "rustfmt.toml",
    "justfile",
    "prek.toml",
    ".uncomment.toml",
}

MAX_PACKAGES = 8


def run(args: list[str], *, capture: bool = False) -> subprocess.CompletedProcess[str]:
    return subprocess.run(args, cwd=REPO, check=True, text=True, capture_output=capture)


def git_output(args: list[str]) -> str:
    return run(["git", *args], capture=True).stdout.strip()


def merge_base() -> str | None:
    for candidate in ("origin/HEAD", "origin/main", "main"):
        try:
            return git_output(["merge-base", "HEAD", candidate])
        except subprocess.CalledProcessError:
            continue
    try:
        return git_output(["rev-parse", "HEAD~1"])
    except subprocess.CalledProcessError:
        return None


def changed_files(base: str | None) -> list[str]:
    files: set[str] = set()
    if base:
        files.update(line for line in git_output(["diff", "--name-only", base]).splitlines() if line)
    untracked = git_output(["ls-files", "--others", "--exclude-standard"])
    files.update(line for line in untracked.splitlines() if line)
    return sorted(files)


def cargo_metadata() -> dict:
    return json.loads(run(["cargo", "metadata", "--format-version", "1"], capture=True).stdout)


def package_for_file(path: str, package_dirs: list[tuple[Path, str]]) -> str | None:
    file = (REPO / path).resolve()
    best: tuple[int, str] | None = None
    for directory, name in package_dirs:
        try:
            file.relative_to(directory)
        except ValueError:
            continue
        depth = len(directory.parts)
        if best is None or depth > best[0]:
            best = (depth, name)
    return best[1] if best else None


def packages_for_files(metadata: dict, rust_files: list[str]) -> tuple[list[str], bool]:
    by_id = {pkg["id"]: pkg["name"] for pkg in metadata["packages"]}
    package_dirs = [
        (Path(pkg["manifest_path"]).parent.resolve(), pkg["name"]) for pkg in metadata["packages"]
    ]

    changed: set[str] = set()
    for path in rust_files:
        name = package_for_file(path, package_dirs)
        if name is None:
            return [], True
        changed.add(name)

    # ~keep
# A changed crate's dependents must be retested: their behaviour can move
    # without a line of their own changing.
    reverse: dict[str, set[str]] = {}
    for node in metadata["resolve"]["nodes"]:
        name = by_id.get(node["id"])
        if name is None:
            continue
        for dep_id in node["dependencies"]:
            dep_name = by_id.get(dep_id)
            if dep_name:
                reverse.setdefault(dep_name, set()).add(name)

    selected = set(changed)
    for name in changed:
        selected.update(reverse.get(name, set()))
    if len(selected) > MAX_PACKAGES:
        return [], True
    return sorted(selected), False


def select_packages(metadata: dict, files: list[str]) -> tuple[list[str], bool]:
    if any(path in FULL_FALLBACK_FILES for path in files):
        return [], True
    if any(path.startswith(FULL_FALLBACK_PREFIXES) for path in files):
        return [], True

    rust_files = [path for path in files if path.endswith(".rs")]
    if not rust_files:
        return [], False
    return packages_for_files(metadata, rust_files)


def run_tests(packages: list[str]) -> None:
    if not packages:
        return
    if shutil.which("cargo-nextest"):
        args = [
            "cargo",
            "nextest",
            "run",
            "--all-features",
            "--profile",
            "agent",
            "--no-tests=pass",
            "--show-progress",
            "none",
            "--cargo-quiet",
            "--success-output",
            "never",
        ]
        for package in packages:
            args.extend(["-p", package])
        run(args)
    else:
        args = ["cargo", "test", "-q", "--all-features"]
        for package in packages:
            args.extend(["-p", package])
        run(args)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--print", action="store_true", help="print the selection without testing")
    args = parser.parse_args()

    base = merge_base()
    files = changed_files(base)
    packages, full = select_packages(cargo_metadata(), files)

    if full:
        if args.print:
            print("full")
            return 0
        print(
            "workspace-level change detected; not running a package subset.\n"
            "  fast gate:   just qa-quick\n"
            "  full gate:   just qa",
            file=sys.stderr,
        )
        return 0

    if args.print:
        print(" ".join(packages) if packages else "none")
        return 0

    if not packages:
        print("test-changed: no Rust changes", file=sys.stderr)
        return 0

    print(f"test-changed: {', '.join(packages)}", file=sys.stderr)
    run_tests(packages)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
