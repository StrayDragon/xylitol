#!/usr/bin/env python3
# ~keep 内环选择器：把当前 diff 映射到门禁层级（T0 静态 / T1 内环 / T2 全量）。
# ~keep 它不是门禁；`just qa` 仍是权威矩阵，`check-quick` 只做变更范围内的提前反馈。

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import dev_test_changed as base

BDD_SURFACE = ("tests/bdd/",)


def bdd_touched(files: list[str]) -> bool:
    for path in files:
        if path.endswith(".feature"):
            return True
        if path.startswith(BDD_SURFACE) and path.endswith(".rs"):
            return True
    return False


FULL_FILES = {
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "justfile",
    ".cargo-crap.toml",
    ".uncomment.toml",
    "llmanspec/config.yaml",
    "skills-lock.json",
}

FULL_PREFIXES = ("tests/", ".github/", ".cargo/", "configs/", "scripts/")


def build_plan(files: list[str]) -> dict:
    reasons: list[str] = []
    bdd = bdd_touched(files)
    dangling = bdd
    full = False
    packages: list[str] = []
    if bdd:
        reasons.append("bdd surface changed (.feature / tests/bdd)")
        full = True
    elif any(path.endswith("Cargo.toml") for path in files):
        reasons.append("cargo manifest change")
        full = True
    elif any(path in FULL_FILES for path in files) or any(
        path.startswith(FULL_PREFIXES) for path in files
    ):
        reasons.append("workspace/root-level change")
        full = True
    else:
        rust_files = [path for path in files if path.endswith(".rs")]
        if rust_files:
            packages, overflow = base.packages_for_files(
                base.cargo_metadata(), rust_files
            )
            if overflow:
                reasons.append("package selection overflow or unmapped path")
                full = True
                packages = []
            else:
                reasons.append("rust packages: " + ", ".join(packages))
        else:
            reasons.append("no rust or bdd changes")
    if full:
        tier = "full"
    elif packages:
        tier = "quick"
    else:
        tier = "static"
    skip = [] if dangling else ["check_dangling_bdd.py"]
    return {
        "tier": tier,
        "packages": [] if full else packages,
        "bdd": bdd,
        "dangling": dangling,
        "skip_checks": skip,
        "reasons": reasons,
        "changed_files": len(files),
    }


def emit_env(plan: dict) -> None:
    print("PLAN_TIER=%s" % plan["tier"])
    print("PLAN_PACKAGES='%s'" % " ".join(plan["packages"]))
    print("PLAN_BDD=%d" % (1 if plan["bdd"] else 0))
    print("PLAN_DANGLING=%d" % (1 if plan["dangling"] else 0))
    print("PLAN_SKIP_CHECKS='%s'" % " ".join(plan["skip_checks"]))
    print("PLAN_REASONS='%s'" % "; ".join(plan["reasons"]))


def main() -> int:
    parser = argparse.ArgumentParser(description="gate tier selection for the current diff")
    parser.add_argument("--json", action="store_true", help="emit the plan as JSON")
    parser.add_argument("--emit-env", action="store_true", help="emit KEY=VALUE lines for eval")
    args = parser.parse_args()
    files = base.changed_files(base.merge_base())
    plan = build_plan(files)
    if args.json:
        print(json.dumps(plan, ensure_ascii=False))
    elif args.emit_env:
        emit_env(plan)
    else:
        print("tier=%s packages=%s bdd=%s dangling=%s" % (
            plan["tier"],
            " ".join(plan["packages"]) or "-",
            plan["bdd"],
            plan["dangling"],
        ))
        print("reasons: " + "; ".join(plan["reasons"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
