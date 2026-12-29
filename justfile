set shell := ["bash", "-euo", "pipefail", "-c"]

# Default gate verbosity: agent-friendly quiet.
# Override: `just qa normal` | `JUST_VERBOSITY=normal just qa`
verbosity_default := env("JUST_VERBOSITY", "quiet")

# Pinned toolchain first: a stray `cargo` from another install reports a
# different version and makes the gate disagree with CI.
export PATH := env_var_or_default("HOME", "/usr") + "/.cargo/bin:" + env_var("PATH")

# Repo Python tooling runs through uv (`pyproject.toml` declares requires-python).
export XYLITOL_PY := "uv run python"

_default:
    @just --list

# Materialize the repo python env and install the git hooks.
setup:
    uv sync --quiet
    prek install -t pre-commit -t commit-msg -t pre-push

# Run cargo fmt (write).
fmt:
    cargo fmt --all

# --- Layer 1: inner loop -------------------------------------------------------
# Seconds-scale, no compile. This is what a commit and a push pay for, and what
# `just qa-quick` runs end to end. Order matters: cheapest static checks first.

# Static checks only (what the git hooks run: fmt + every check_*.py).
[arg('verbosity', pattern='quiet|normal|verbose')]
static verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    shopt -s nullglob
    files=(scripts/check_*.py)
    if [[ "${#files[@]}" -eq 0 ]]; then
      echo "error: no scripts/check_*.py on disk; the gate must not run zero checks" >&2
      exit 1
    fi
    extra=()
    if [[ "{{verbosity}}" == "verbose" ]]; then
      extra+=(--verbose)
    fi
    for f in "${files[@]}"; do
      $XYLITOL_PY "$f" --check "${extra[@]+"${extra[@]}"}"
    done

# Incremental tests for the crates the current diff touches. Not a gate: it
# narrows the feedback loop so a broken crate surfaces before `just qa`.
test-changed:
    $XYLITOL_PY scripts/dev_test_changed.py

# Layer 1 entry: the git hooks, run over every file. No compile.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-quick verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    start=$(date +%s%N)
    quiet=()
    if [[ "{{verbosity}}" == "quiet" ]]; then
      quiet=(-q)
    fi
    prek ${quiet[@]+"${quiet[@]}"} run --stage pre-commit --all-files
    prek ${quiet[@]+"${quiet[@]}"} run --stage pre-push --all-files
    end=$(date +%s%N)
    printf 'qa-quick: %d ms\n' $(( (end - start) / 1000000 ))

# --- Layer 2: final gate -------------------------------------------------------
# Compile-heavy and authoritative. CI calls `just qa` and nothing else, so a
# local green and a CI green mean the same thing.

# Clippy with warnings denied (workspace lib + bins + tests, all features).
[arg('verbosity', pattern='quiet|normal|verbose')]
lint verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    export CARGO_BUILD_WARNINGS=deny
    case "{{verbosity}}" in
      quiet)   cargo clippy -q --workspace --all-features --all-targets --message-format=short -- -D warnings ;;
      normal)  cargo clippy --workspace --all-features --all-targets -- -D warnings ;;
      verbose) cargo clippy -v --workspace --all-features --all-targets -- -D warnings ;;
    esac

# Workspace tests (nextest when available, cargo test otherwise).
[arg('verbosity', pattern='quiet|normal|verbose')]
test verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    if command -v cargo-nextest >/dev/null; then
      # `--no-tests=pass`: a skeleton with zero tests is not a failure.
      case "{{verbosity}}" in
        quiet)   cargo nextest run --workspace --all-features --profile agent --no-tests=pass --show-progress none --cargo-quiet --success-output never ;;
        normal)  cargo nextest run --workspace --all-features --profile ci --no-tests=pass --show-progress none ;;
        verbose) cargo nextest run --workspace --all-features --profile ci --no-tests=pass ;;
      esac
    else
      case "{{verbosity}}" in
        quiet)   cargo test -q --workspace --all-features ;;
        normal)  cargo test --workspace --all-features ;;
        verbose) cargo test -v --workspace --all-features ;;
      esac
    fi

# Read-only formatting check (what CI runs).
[arg('verbosity', pattern='quiet|normal|verbose')]
fmt-check verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo fmt -q --all -- --check ;;
      normal)  cargo fmt --all -- --check ;;
      verbose) cargo fmt -v --all -- --check ;;
    esac

# Build API docs without warnings.
[arg('verbosity', pattern='quiet|normal|verbose')]
doc-check verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    export RUSTDOCFLAGS="-D warnings"
    case "{{verbosity}}" in
      quiet)   cargo doc -q --workspace --no-deps ;;
      normal)  cargo doc --workspace --no-deps ;;
      verbose) cargo doc -v --workspace --no-deps ;;
    esac

# Run doc tests.
[arg('verbosity', pattern='quiet|normal|verbose')]
doc-test verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo test -q --workspace --doc ;;
      normal)  cargo test --workspace --doc ;;
      verbose) cargo test -v --workspace --doc ;;
    esac

# Specs / change / theorem structural validate + native code anchors (strict).
spec-validate:
    @llman-sdd theorem check --strict
    @llman-sdd validate --all --strict
    @llman-sdd validate --anchors --strict

# nsh app: type check and headless tests. Kept out of `qa` because the nsh CLI is
# not a Rust toolchain dependency; CI runs it as its own job.
[arg('verbosity', pattern='quiet|normal|verbose')]
app-check verbosity=verbosity_default:
    cd app && nsh check

app-test:
    cd app && nsh test

# Rebuild deterministic vendored pure-JS runtime bundles (e.g. XState v5 pure subset).
app-vendor:
    cd tools/ui-state-check && bun run build-vendor.ts

# Dev-only XState v5 vendor drift check + Model-Based Testing against runtime app/src/navigation.ts.
# 进程级内存上限护住穷举搜索；Linux 优先 cgroup MemoryMax，退回 prlimit 地址空间上限。
app-mbt:
    #!/usr/bin/env bash
    set -euo pipefail
    cd tools/ui-state-check
    bun run build-vendor.ts --check
    limit=()
    if [[ "$(uname -s)" == "Linux" ]]; then
      if command -v systemd-run >/dev/null 2>&1 \
        && systemd-run --user --scope -p MemoryMax=2G -- true >/dev/null 2>&1; then
        limit=(systemd-run --user --scope -p MemoryMax=2G --)
      elif command -v prlimit >/dev/null 2>&1; then
        limit=(prlimit --as=$((2 * 1024 * 1024 * 1024)))
      fi
    elif command -v prlimit >/dev/null 2>&1; then
      limit=(prlimit --as=$((2 * 1024 * 1024 * 1024)))
    fi
    ${limit[@]+"${limit[@]}"} bun test --timeout 30000

# Full nsh app verification gate (nsh check + nsh test + XState MBT).
app-verify: app-check app-test app-mbt

# Single-binary release build: bake app bundle + web assets behind XYLITOL_EMBED_APP=1.
release-build:
    cd app && nsh build --release && nsh package --target web -o .nsh/out/web
    XYLITOL_EMBED_APP=1 cargo build --release -p xylitol-cli

# Layer 2 entry: the fast set first, then the compile-heavy set, then the
# slowest (docs) last, so a broken commit fails cheaply.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa verbosity=verbosity_default: \
    (qa-quick verbosity) \
    (lint verbosity) \
    (test verbosity) \
    (doc-check verbosity) \
    (doc-test verbosity)
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ "{{verbosity}}" != "quiet" ]]; then
      echo "qa passed!"
    fi
