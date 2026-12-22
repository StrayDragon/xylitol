#!/usr/bin/env python3
"""门禁检查：全仓变更行注释卫生（只读）。

在仓库根目录 `.` 运行 `uncomment --check --changed-lines --changed-only`，
尽可能覆盖全部受控文件，仅拒绝当前分支变更行上新增的复述式注释，绝不改写工作区。
需要保留的中文说明注释请在其上一行或同行标注 `~keep`。

豁免清单与每条理由见 `.uncomment.toml`。
临时跳过：XYLITOL_SKIP_UNCOMMENT=1
基准分支：UNCOMMENT_BASE，依次回退 origin/HEAD、origin/main、main、HEAD~1。

用法：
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
    parser.add_argument("--check", action="store_true", help="只读门禁检查模式")
    parser.add_argument("--verbose", action="store_true", help="通过时输出简要摘要")
    args = parser.parse_args()

    if os.environ.get("XYLITOL_SKIP_UNCOMMENT") == "1":
        print("check_uncomment: skipped (XYLITOL_SKIP_UNCOMMENT=1)")
        return 0

    if shutil.which("uncomment") is None:
        print(
            "error: 未在 PATH 中找到 uncomment（安装：cargo install uncomment --locked）",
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
        ".",
    ]
    code = subprocess.run(cmd, cwd=REPO).returncode
    if code != 0:
        return code

    if args.verbose:
        print(f"ok: 全仓变更行注释卫生通过 (base={base})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
