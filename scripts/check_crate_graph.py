#!/usr/bin/env python3
"""门禁检查：3 条机械强制依赖铁律（根 AGENTS.md 与 llmanspec/theorems/layer-and-dependency-boundaries.yaml）。

  1. 契约与内核叶子约束：`xylitol-sdk` 不得依赖任何 workspace crate；`xylitol-core`
     仅允许依赖 `xylitol-sdk`。两者均不得依赖 `rutis`、`rusqlite`、`reqwest`、`rmcp`、
     `nsh-*` 或任何厂商模型 SDK。
  2. 插件框架隔离：`rutis` / `rutis-loader` 只允许出现在组合根 `xylitol-host`，
     且不得提升进 `[workspace.dependencies]`。
  3. 前端框架隔离：`nsh-*` 只允许出现在 `app/` 与 `xylitol-cli` 界面挂载层，
     且不得提升进 `[workspace.dependencies]`。

workspace 成员从根 `Cargo.toml` 的 `[workspace].members` 动态发现，新增 crate 自动纳入检查。

用法：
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

# ~keep 铁律 1：契约层与内核允许依赖的 workspace crate 白名单（内核仅可依赖契约层）。
LEAF_ALLOWED_WORKSPACE: dict[str, frozenset[str]] = {
    "xylitol-sdk": frozenset(),
    "xylitol-core": frozenset({"xylitol-sdk"}),
}

# ~keep 铁律 1：契约层与内核严禁拉入的实现级/框架级外部依赖。
LEAF_FORBIDDEN = frozenset(
    {
        "rutis",
        "rutis-loader",
        "rusqlite",
        "reqwest",
        "rmcp",
        "async-openai",
        "anthropic",
        "anthropic-sdk-rust",
        "quickjs-oxide",
        "quickjs-oxide-core",
    }
)

# ~keep 铁律 2 / 3：单一归属约束（仅允许指定 crate 直接依赖）。
RUTIS_OWNER = "xylitol-host"
NSH_OWNERS = frozenset({"xylitol-cli"})


def load_toml(path: Path) -> dict[str, object]:
    with path.open("rb") as fh:
        return tomllib.load(fh)


def member_manifests() -> list[tuple[str, Path]]:
    """按根 Cargo.toml 发现全部 workspace 成员及其 manifest 路径。"""
    root = load_toml(ROOT_MANIFEST)
    workspace = root.get("workspace")
    if not isinstance(workspace, dict):
        raise SystemExit("error: 根 Cargo.toml 缺少 [workspace]")
    patterns = workspace.get("members")
    if not isinstance(patterns, list) or not patterns:
        raise SystemExit("error: [workspace].members 缺失或为空")

    manifests: dict[str, Path] = {}
    for pattern in patterns:
        matches = sorted(REPO.glob(str(pattern)))
        if not matches:
            raise SystemExit(f"error: workspace 成员模式未匹配任何目录: {pattern}")
        for member in matches:
            manifest = member / "Cargo.toml"
            if not manifest.is_file():
                continue
            package = load_toml(manifest).get("package")
            name = package.get("name") if isinstance(package, dict) else None
            if not isinstance(name, str):
                raise SystemExit(f"error: {manifest.relative_to(REPO)} 缺少 [package].name")
            manifests[name] = manifest
    return sorted(manifests.items())


def dependency_names(manifest: dict[str, object]) -> set[str]:
    names: set[str] = set()
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        table = manifest.get(section)
        if isinstance(table, dict):
            names.update(str(key) for key in table)
    return names


def check_leaf(
    package: str,
    deps: set[str],
    workspace_names: set[str],
    allowed_workspace: frozenset[str],
) -> list[str]:
    errors = []
    upstream = sorted((deps & workspace_names) - allowed_workspace)
    if upstream:
        allowed_hint = (
            f"（仅允许 {sorted(allowed_workspace)}）" if allowed_workspace else "（零 workspace 依赖）"
        )
        errors.append(f"{package}: 禁止依赖 workspace crate {upstream}{allowed_hint}")
    forbidden = sorted(deps & LEAF_FORBIDDEN)
    if forbidden:
        errors.append(f"{package}: 禁止依赖外部实现 crate {forbidden}")
    return errors


def check_owner(package: str, deps: set[str], crate: str, owner: str) -> list[str]:
    if crate in deps and package != owner:
        return [f"{package}: 禁止依赖 {crate}（仅 {owner} 允许）"]
    return []


def check_nsh(package: str, deps: set[str]) -> list[str]:
    nsh = sorted(dep for dep in deps if dep.startswith("nsh-"))
    if nsh and package not in NSH_OWNERS:
        return [f"{package}: 禁止依赖 {nsh}（nsh-* 仅允许 app/ 与 {sorted(NSH_OWNERS)}）"]
    return []


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="只读门禁检查模式")
    parser.add_argument("--verbose", action="store_true", help="通过时输出简要摘要")
    args = parser.parse_args()

    members = member_manifests()
    workspace_names = {name for name, _ in members}
    errors: list[str] = []

    for package, manifest_path in members:
        manifest = load_toml(manifest_path)
        deps = dependency_names(manifest)
        if package in LEAF_ALLOWED_WORKSPACE:
            errors.extend(
                check_leaf(package, deps, workspace_names, LEAF_ALLOWED_WORKSPACE[package])
            )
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
                    f"[workspace.dependencies]: 禁止提升 {crate}（仅 {RUTIS_OWNER} 允许依赖）"
                )
        for crate in sorted(dep for dep in hoisted if dep.startswith("nsh-")):
            errors.append(
                f"[workspace.dependencies]: 禁止提升 {crate}（nsh-* 仅允许 app/ 与 {sorted(NSH_OWNERS)}）"
            )

    if errors:
        print("error: 依赖图门禁失败:", file=sys.stderr)
        for item in errors:
            print(f"  {item}", file=sys.stderr)
        return 1

    if args.verbose:
        print(f"ok: {len(members)} crates; 3 条依赖铁律全部通过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
