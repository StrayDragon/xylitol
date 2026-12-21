#!/usr/bin/env python3
"""QA gate contract check for just qa / qa-e2e.

The QA entry structure is verified here: recipes, aliases, docs pointers,
PTY test inventory, check-script wiring, prek separation and read-only
uncomment wiring. Recipe command details stay in justfile.

Usage:
  uv run scripts/check_qa_gate.py --check
  uv run scripts/check_qa_gate.py --check --verbose
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

QA_REQUIRED_DEPS = (
    "qa-quick",
    "lint",
    "test",
    "test-tui",
    "qa-doc-check",
    "qa-doc-test",
)

# ~keep 快集合准入：单步 warm 低于 5 秒且不触发 cargo 编译。
# fmt 在钩子里是写入式（qa-fmt-write），只读式（qa-fmt-check）留在 `qa`/CI。
QA_QUICK_REQUIRED_STEPS = (
    "just qa-fmt-write",
    "just qa-check-tui-tokens",
    "just qa-check-complexity",
    "just qa-check-scripts-wired",
    "just qa-check-scripts",
    "just qa-spec-validate",
    "just qa-graph-anchors-root",
    "just qa-graph-anchors-packages",
)

# ~keep 提交档：fmt 写入 + 毫秒级只读检查（全部 <1.5s）。
QA_COMMIT_STAGE_STEPS = (
    "just qa-fmt-write",
    "just qa-check-tui-tokens",
    "just qa-check-complexity",
    "just qa-check-scripts-wired",
    "just qa-graph-anchors-root",
    "just qa-graph-anchors-packages",
)

# ~keep 秒级只读步骤留到 push 兜底（scripts ~2.3s / spec ~1.2s）。
QA_PUSH_ONLY_STEPS = (
    "just qa-check-scripts",
    "just qa-spec-validate",
)

QA_RECIPE_TOKENS = {
    "qa-fmt-check": ("cargo fmt", "--check"),
    "lint": ("cargo clippy", "--all-features", "-D warnings"),
    "test": ("nextest", "--all-features"),
    "test-tui": ("cargo test", "xylitol-tui"),
    "qa-doc-check": ("cargo doc", "--all-features"),
    "qa-doc-test": ("--doc", "--all-features"),
    "qa-check-tui-tokens": ("scripts/check_tui_tokens.py",),
    "qa-check-complexity": ("cccc", "--max-cognitive"),
    "qa-check-scripts-wired": ("files=(scripts/check_*.py scripts/check-*.py)",),
    "qa-check-scripts": ('files=(scripts/check_*.py scripts/check-*.py)', '"${files[@]}"'),
    "test-tui-e2e": ("--test tui_e2e", "--ignored"),
    "test-tui-e2e-pty": ("--test tui_e2e", "--ignored", "pty"),
}

RECIPE_LINE = re.compile(r"^([A-Za-z_][A-Za-z0-9_-]*)(?:[^:\n]*):(?!=)(.*)$")
ALIAS_LINE = re.compile(
    r"^alias\s+([A-Za-z_][A-Za-z0-9_-]*)\s*:=\s*([A-Za-z_][A-Za-z0-9_-]*)\s*$"
)
DEP_LINE = re.compile(r"\(\s*([A-Za-z_][A-Za-z0-9_-]*)")


def read_text(rel: str) -> str:
    return (REPO / rel).read_text(encoding="utf-8")


def parse_justfile(source: str) -> tuple[dict[str, dict[str, object]], dict[str, str]]:
    lines = source.splitlines()
    recipes: dict[str, dict[str, object]] = {}
    aliases: dict[str, str] = {}
    i = 0
    while i < len(lines):
        line = lines[i]
        if not line.strip() or line[0].isspace():
            i += 1
            continue
        alias_match = ALIAS_LINE.match(line)
        if alias_match:
            aliases[alias_match.group(1)] = alias_match.group(2)
            i += 1
            continue
        header = line
        while header.rstrip().endswith("\\") and i + 1 < len(lines):
            i += 1
            header = header.rstrip()[:-1] + " " + lines[i].strip()
        match = RECIPE_LINE.match(header)
        if not match:
            i += 1
            continue
        name = match.group(1)
        deps = DEP_LINE.findall(match.group(2))
        body: list[str] = []
        j = i + 1
        while j < len(lines):
            body_line = lines[j]
            if not body_line.strip() or body_line[0] in " \t":
                body.append(body_line)
                j += 1
            else:
                break
        recipes[name] = {"deps": deps, "body": "\n".join(body)}
        i = j
    return recipes, aliases


def check_qa_recipe(recipes: dict[str, dict[str, object]], errors: list[str]) -> None:
    qa = recipes.get("qa")
    if qa is None:
        errors.append("justfile: missing qa recipe")
        return
    deps = qa["deps"]
    assert isinstance(deps, list)
    body = qa["body"]
    assert isinstance(body, str)
    for name in QA_REQUIRED_DEPS:
        if name not in deps:
            errors.append(f"justfile: qa recipe must depend on {name}")
    indices = [deps.index(name) for name in QA_REQUIRED_DEPS if name in deps]
    if indices != sorted(indices):
        errors.append("justfile: qa recipe dependencies must keep the qa-quick/lint/test/tui/doc order")
    # ~keep 快集合以单个依赖引入；内联回 qa 会让每次全量门禁重复执行。
    for step in QA_QUICK_REQUIRED_STEPS:
        if step in body:
            errors.append(f"justfile: qa must not inline {step!r}; it belongs to qa-quick")
    for needle in ("test-tui-e2e", "test-tui-e2e-pty", "test-tui-e2e-tmux"):
        if needle in deps or needle in body:
            errors.append(f"justfile: qa recipe must not include {needle}")
    if "complexity" in deps:
        errors.append("justfile: qa recipe must use qa-check-complexity, not the soft complexity radar")
    for dep in deps:
        if str(dep).startswith("cleanup_"):
            errors.append(f"justfile: qa recipe must not run maintenance script {dep}")
    if "scripts/cleanup_" in body:
        errors.append("justfile: qa recipe must not run cleanup scripts")


def check_qa_quick_recipe(recipes: dict[str, dict[str, object]], errors: list[str]) -> None:
    recipe = recipes.get("qa-quick")
    if recipe is None:
        errors.append("justfile: missing qa-quick recipe")
        return
    body = recipe["body"]
    assert isinstance(body, str)
    deps = recipe["deps"]
    assert isinstance(deps, list)
    # ~keep 快集合的组成归 prek.toml（`check_prek` 逐条钉住）；recipe 只做入口。
    if "prek" not in body:
        errors.append("justfile: qa-quick must run prek (the fast gate lives in prek.toml)")
    # ~keep `--all-files` 只跑当前 stage，两档都必须显式点名。
    for stage in ("pre-commit", "pre-push"):
        if f"--stage {stage}" not in body:
            errors.append(f"justfile: qa-quick must run the {stage} stage explicitly")
    # ~keep 编译级慢步骤不得进快集合。
    for slow in ("lint", "test", "test-tui", "qa-doc-check", "qa-doc-test"):
        if slow in deps:
            errors.append(f"justfile: qa-quick must not depend on slow step {slow}")
    for token in ("cargo clippy", "cargo nextest", "cargo test", "cargo doc"):
        if token in body:
            errors.append(f"justfile: qa-quick must stay compile-free, found {token!r}")


def check_recipes(recipes: dict[str, dict[str, object]], errors: list[str]) -> None:
    for name, tokens in QA_RECIPE_TOKENS.items():
        recipe = recipes.get(name)
        if recipe is None:
            errors.append(f"justfile: missing recipe {name}")
            continue
        body = recipe["body"]
        assert isinstance(body, str)
        for token in tokens:
            if token not in body:
                errors.append(f"justfile: recipe {name} must contain {token!r}")


def check_aliases(aliases: dict[str, str], errors: list[str]) -> None:
    # ~keep 单一门禁名；check / ci 别名会把全量矩阵藏在廉价词后面。
    for name, target in sorted(aliases.items()):
        if target in ("qa", "qa-quick"):
            errors.append(
                f"justfile: alias {name} must not shadow {target}; call the recipe directly"
            )


def check_e2e(recipes: dict[str, dict[str, object]], errors: list[str]) -> None:
    recipe = recipes.get("qa-e2e")
    if recipe is None:
        errors.append("justfile: missing qa-e2e recipe")
        return
    deps = recipe["deps"]
    assert isinstance(deps, list)
    for name in ("qa", "test-tui-e2e"):
        if name not in deps:
            errors.append(f"justfile: qa-e2e recipe must depend on {name}")
    if "qa" in deps and "test-tui-e2e" in deps and deps.index("qa") > deps.index("test-tui-e2e"):
        errors.append("justfile: qa-e2e recipe must run qa before test-tui-e2e")


def check_prek(errors: list[str]) -> None:
    try:
        source = read_text("prek.toml")
    except FileNotFoundError:
        errors.append("prek.toml: missing")
        return
    # ~keep prek 自身用宽松解析器，非法 TOML 也能跑；这里用严格解析兜住编辑器报错。
    try:
        config = tomllib.loads(source)
    except tomllib.TOMLDecodeError as error:
        errors.append(f"prek.toml: invalid TOML ({error})")
        return

    hooks = [
        hook
        for repo in config.get("repos", [])
        if repo.get("repo") == "local"
        for hook in repo.get("hooks", [])
    ]
    entries = [hook.get("entry", "") for hook in hooks]
    for required in QA_QUICK_REQUIRED_STEPS:
        if required not in entries:
            errors.append(f"prek.toml: fast gate must include hook {required!r}")
    for entry in entries:
        if not entry.startswith("just "):
            errors.append(f"prek.toml: hook entry {entry!r} must call a just recipe")

    # ~keep 两档按实测耗时切分：commit 只留毫秒级，push 兜住秒级。
    stages_by_entry = {
        hook.get("entry", ""): set(hook.get("stages", [])) for hook in hooks
    }
    for entry in QA_COMMIT_STAGE_STEPS:
        if "pre-commit" not in stages_by_entry.get(entry, set()):
            errors.append(f"prek.toml: {entry!r} must run at the pre-commit stage")
    for entry in QA_PUSH_ONLY_STEPS:
        if "pre-push" not in stages_by_entry.get(entry, set()):
            errors.append(f"prek.toml: {entry!r} must run at the pre-push stage")
        if "pre-commit" in stages_by_entry.get(entry, set()):
            errors.append(
                f"prek.toml: {entry!r} is seconds-scale; keep it out of the pre-commit stage"
            )

    # ~keep 慢步骤只属于 `just qa`，不得进任何提交钩子。
    for lineno, line in enumerate(source.splitlines(), 1):
        code = line.split("#", 1)[0]
        for slow in ("cargo clippy", "cargo nextest", "cargo test", "cargo doc"):
            if slow in code:
                errors.append(
                    f"prek.toml:{lineno}: {slow!r} belongs to `just qa`, not the commit hook"
                )


def check_docs(errors: list[str]) -> None:
    docs = {
        "AGENTS.md": read_text("AGENTS.md"),
        ".agents/skills/xylitol-dev/references/qa-gates.md": read_text(
            ".agents/skills/xylitol-dev/references/qa-gates.md"
        ),
    }
    for label, text in docs.items():
        if not re.search(r"just qa(?!-)", text):
            errors.append(f"{label}: must mention just qa")
        if "just qa-quick" not in text:
            errors.append(f"{label}: must mention just qa-quick")
        if "just qa-e2e" not in text:
            errors.append(f"{label}: must mention just qa-e2e")
    skill = docs[".agents/skills/xylitol-dev/references/qa-gates.md"]
    for needle in ("package-tui-testing", "tui-harness"):
        if needle not in skill:
            errors.append(
                ".agents/skills/xylitol-dev/references/qa-gates.md: "
                f"must point to TUI methodology source {needle}"
            )


def check_uncomment(errors: list[str]) -> None:
    source = read_text("scripts/check_uncomment.py")
    match = re.search(r"^def run_uncomment_check\b.*?(?=^def\s|\Z)", source, re.M | re.S)
    if match is None:
        errors.append("scripts/check_uncomment.py: missing run_uncomment_check")
        return
    body = match.group(0)
    for token in ("--check", "--changed-lines"):
        if token not in body:
            errors.append(f"scripts/check_uncomment.py: run_uncomment_check must pass {token}")
    for token in ("--fix", "--write"):
        if token in body:
            errors.append(f"scripts/check_uncomment.py: run_uncomment_check must not pass {token}")


def check_pty(errors: list[str]) -> None:
    path = REPO / "tests/tui_e2e/pty.rs"
    if not path.is_file():
        errors.append("tests/tui_e2e/pty.rs: missing")
        return
    source = path.read_text(encoding="utf-8")
    if not re.search(
        r"#\[test\]\s*\n\s*#\[ignore[^\n]*\]\s*\n\s*fn pty_product_fake_session_tree_opens_search_help\s*\(",
        source,
    ):
        errors.append(
            "tests/tui_e2e/pty.rs: missing #[ignore] pty_product_fake_session_tree_opens_search_help"
        )
    for needle in ("Type to search", "fold/unfold"):
        if needle not in source:
            errors.append(f"tests/tui_e2e/pty.rs: session-tree E2E must contain {needle!r}")


def check_contract() -> list[str]:
    errors: list[str] = []
    recipes, aliases = parse_justfile(read_text("justfile"))
    check_qa_recipe(recipes, errors)
    check_qa_quick_recipe(recipes, errors)
    check_recipes(recipes, errors)
    check_aliases(aliases, errors)
    check_e2e(recipes, errors)
    check_prek(errors)
    check_docs(errors)
    check_uncomment(errors)
    check_pty(errors)
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="non-mutating gate (default)")
    parser.add_argument("--verbose", action="store_true", help="print ok summary on success")
    args = parser.parse_args()
    errors = check_contract()
    if errors:
        for error in errors:
            print(f"error: {error}", file=sys.stderr)
        return 1
    if args.verbose:
        print("ok: QA gate contract (qa / qa-quick / qa-e2e / docs / PTY / prek / uncomment)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
