#!/usr/bin/env python3
"""QA check: the three mechanical dependency rules from the foundation invariants.

The rules (`.tmp/arch/00-foundation-invariants.md` §5) are the whole contract:

  1. `xylitol-sdk` and `xylitol-core` never depend on anything upstream: no other
     workspace crate, and none of `rutis`, `rusqlite`, `reqwest`, `rmcp`, `nsh-*`,
     or a vendor model SDK.
  2. `rutis` / `rutis-loader` appear only in `xylitol-host`.
  3. `nsh-*` appears only in `app/` and the `xylitol-cli` UI mount layer.

Membership is read from the root manifest, so adding a crate needs no edit here.
The dependency direction between the other crates is a design decision for later
topics; this gate only pins the three rules above, which are the ones a client,
a protocol adapter, or a plugin cannot afford to have broken.

Usage:
  uv run scripts/check_crate_graph.py
  uv run scripts/check_crate_graph.py --check --verbose
"""

from __future__ import annotations

import argparse
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
ROOT_MANIFEST = REPO / "Cargo.toml"

# ~keep
# Rule 1: these crates are the shared contract. Anything upstream of them turns
# the contract into an implementation.
LEAF_CRATES = frozenset({"xylitol-sdk", "xylitol-core"})

# ~keep
# Rule 1: what a contract crate must never pull in, whatever the reason.
LEAF_FORBIDDEN = frozenset(
    {
        "rutis",
        "rutis-loader",
        "rusqlite",
        "reqwest",
        "rmcp",
        "async-openai",
        "anthropic-sdk-rust",
    }
)

# ~keep
# Rule 2 / 3: single-owner crates. `None` means "any member" is fine.
RUTIS_OWNER = "xylitol-host"
NSH_OWNERS = frozenset({"xylitol-cli"})

DEP_SECTIONS = (
    "dependencies",
    "dev-dependencies",
    "build-dependencies",
    "workspace.dependencies",
)


def load_toml(path: Path) -> dict[str, object]:
    with path.open("rb") as fh:
        return tomllib.load(fh)


def member_manifests() -> list[tuple[str, Path]]:
    """Every workspace member as (package name, manifest path).

    Members are globs, so the set is discovered rather than listed: adding a crate
    to the workspace cannot silently escape the gate.
    """
    root = load_toml(ROOT_MANIFEST)
    workspace = root.get("workspace")
    if not isinstance(workspace, dict):
        raise SystemExit("error: root Cargo.toml has no [workspace]")
    patterns = workspace.get("members")
    if not isinstance(patterns, list) or not patterns:
        raise SystemExit("error: [workspace].members missing or empty")

    manifests: dict[str, Path] = {}
    for pattern in patterns:
        matches = sorted(REPO.glob(str(pattern)))
        if not matches:
            raise SystemExit(f"error: workspace member pattern matched nothing: {pattern}")
        for member in matches:
            manifest = member / "Cargo.toml"
            if not manifest.is_file():
                continue
            package = load_toml(manifest).get("package")
            name = package.get("name") if isinstance(package, dict) else None
            if not isinstance(name, str):
                raise SystemExit(f"error: {manifest.relative_to(REPO)} has no [package].name")
            manifests[name] = manifest
    return sorted(manifests.items())


def dependency_names(manifest: dict[str, object]) -> set[str]:
    names: set[str] = set()
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        table = manifest.get(section)
        if isinstance(table, dict):
            names.update(str(key) for key in table)
    return names


def check_leaf(package: str, deps: set[str], workspace_names: set[str]) -> list[str]:
    errors = []
    upstream = sorted(deps & workspace_names)
    if upstream:
        errors.append(
            f"{package}: must not depend on workspace crates {upstream} "
            f"(it is the shared contract layer)"
        )
    forbidden = sorted(deps & LEAF_FORBIDDEN)
    if forbidden:
        errors.append(f"{package}: must not depend on {forbidden}")
    return errors


def check_owner(package: str, deps: set[str], crate: str, owner: str) -> list[str]:
    if crate in deps and package != owner:
        return [f"{package}: must not depend on {crate} (only {owner} may)"]
    return []


def check_nsh(package: str, deps: set[str]) -> list[str]:
    nsh = sorted(dep for dep in deps if dep.startswith("nsh-"))
    if nsh and package not in NSH_OWNERS:
        return [
            f"{package}: must not depend on {nsh} "
            f"(nsh-* belongs to app/ and {sorted(NSH_OWNERS)})"
        ]
    return []


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="read-only gate (the only mode)")
    parser.add_argument("--verbose", action="store_true", help="print an ok summary on success")
    args = parser.parse_args()

    members = member_manifests()
    workspace_names = {name for name, _ in members}
    errors: list[str] = []

    for package, manifest_path in members:
        manifest = load_toml(manifest_path)
        deps = dependency_names(manifest)
        if package in LEAF_CRATES:
            errors.extend(check_leaf(package, deps, workspace_names))
        errors.extend(check_owner(package, deps, "rutis", RUTIS_OWNER))
        errors.extend(check_owner(package, deps, "rutis-loader", RUTIS_OWNER))
        errors.extend(check_nsh(package, deps))

    root = load_toml(ROOT_MANIFEST)
    workspace_deps = root.get("workspace", {}).get("dependencies")  # type: ignore[union-attr]
    if isinstance(workspace_deps, dict):
        hoisted = {str(key) for key in workspace_deps}
        for crate in ("rutis", "rutis-loader"):
            if crate in hoisted:
                errors.append(
                    f"[workspace.dependencies]: must not hoist {crate} "
                    f"(only {RUTIS_OWNER} may depend on it)"
                )
        for crate in sorted(dep for dep in hoisted if dep.startswith("nsh-")):
            errors.append(
                f"[workspace.dependencies]: must not hoist {crate} "
                f"(nsh-* belongs to app/ and {sorted(NSH_OWNERS)})"
            )

    if errors:
        print("error: crate graph gate failed:", file=sys.stderr)
        for item in errors:
            print(f"  {item}", file=sys.stderr)
        return 1

    if args.verbose:
        print(f"ok: {len(members)} crates; 3 dependency rules hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
