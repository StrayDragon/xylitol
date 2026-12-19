set shell := ["bash", "-euo", "pipefail", "-c"]
# just 1.46+ [arg] attributes (pattern / long options).
set unstable

# Default gate verbosity: agent-friendly quiet.
# Override: `just qa normal` | `just qa verbose` | `JUST_VERBOSITY=normal just qa`
# - quiet: native quiet flags; scripts omit --verbose (silent success, errors still print)
# - normal: human-readable tool defaults; scripts still quiet unless verbose
# - verbose: tool -v where useful; scripts get --verbose
verbosity_default := env("JUST_VERBOSITY", "quiet")

# Pinned toolchain first (rust-toolchain.toml lives in this repo; Homebrew stable
# cargo reports a different version and makes `llman-sdd validate --specs` fail).
export PATH := env_var_or_default("HOME", "/usr") + "/.cargo/bin:" + env_var("PATH")

# Gate scripts need Python >= 3.11 (`tomllib`). macOS system python3 is 3.9, so
# pick the newest interpreter that can import it; fall back to python3 and let
# the gate report the missing module instead of silently skipping.
python_gate := shell("for p in python3.13 python3.12 python3.11 python3; do command -v \"$p\" >/dev/null 2>&1 && \"$p\" -c 'import tomllib' >/dev/null 2>&1 && { printf '%s' \"$p\"; exit 0; }; done; printf '%s' python3")
export XYLITOL_PY := python_gate

_default:
    @just --list

# Install prek hooks (+ optional complexity CLI into .tools/).
setup:
    #!/usr/bin/env bash
    set -euo pipefail
    : "${WASI_SDK_PATH:?run 'just wasi-sdk' to install WASI SDK 24, then export WASI_SDK_PATH (codemode guest build needs it)}"
    # pre-commit + commit-msg only: prek owns text hygiene and the commit
    # convention; cargo gates live in `just qa` (manual / CI), never hooks.
    prek install -t pre-commit -t commit-msg
    # LFS pre-push is owned by git-lfs's native hooks (pre-push + post-*),
    # NOT by prek. Idempotent; also fixes fresh clones missing hooks.
    git lfs install --local
    if ! command -v cccc-rs >/dev/null && [[ ! -x .tools/bin/cccc-rs ]]; then
      cargo install cccc-rs-cli --version 0.4.0 --locked --root .tools
    fi

# Run cargo fmt (write).
fmt:
    cargo fmt

# Clippy with warnings denied (workspace lib + bins + tests, all features).
# CARGO_BUILD_WARNINGS=deny matches CI: rustc warnings in test targets fail
# the build there, so they must fail locally too.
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

# Clippy on all targets — local / pre-PR.
# Extra compile-off paths that `just lint` (all-features) never builds:
#   - xylitol-tui --no-default-features (highlight stub)
#   - xylitol default minus otel (W1.3b stub; cli/tui/server/mcp still on)
[arg('verbosity', pattern='quiet|normal|verbose')]
lint-all verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    export CARGO_BUILD_WARNINGS=deny
    case "{{verbosity}}" in
      quiet)
        cargo clippy -q --workspace --all-features --all-targets --message-format=short -- -D warnings
        cargo clippy -q -p xylitol-tui --all-targets --message-format=short -- -D warnings
        cargo check -q -p xylitol-tui --no-default-features --message-format=short
        cargo clippy -q -p xylitol --no-default-features --features cli,tui,server,mcp --message-format=short -- -D warnings
        ;;
      normal)
        cargo clippy --workspace --all-features --all-targets -- -D warnings
        cargo clippy -p xylitol-tui --all-targets -- -D warnings
        cargo check -p xylitol-tui --no-default-features
        cargo clippy -p xylitol --no-default-features --features cli,tui,server,mcp -- -D warnings
        ;;
      verbose)
        cargo clippy -v --workspace --all-features --all-targets -- -D warnings
        cargo clippy -v -p xylitol-tui --all-targets -- -D warnings
        cargo check -v -p xylitol-tui --no-default-features
        cargo clippy -v -p xylitol --no-default-features --features cli,tui,server,mcp -- -D warnings
        ;;
    esac

# Workspace test matrix (nextest profile agent/ci, or cargo test fallback).
# NOT in this matrix:
#   - xylitol-tui → sole runner is `just test-tui` (in-process #[serial]
#     coordination, TUI harness methodology SSOT).
# -E restates the gate matrix even if nextest.toml default-filter changes.
[arg('verbosity', pattern='quiet|normal|verbose')]
test verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    matrix=(-E 'not package(xylitol-tui)')
    if command -v cargo-nextest >/dev/null; then
      case "{{verbosity}}" in
        quiet)
          # Failures only; keep one Summary line from the agent profile.
          cargo nextest run --workspace --all-features --profile agent \
            "${matrix[@]}" --show-progress none --cargo-quiet \
            --success-output never
          ;;
        normal)
          cargo nextest run --workspace --all-features --profile ci \
            "${matrix[@]}" --show-progress none
          ;;
        verbose)
          cargo nextest run --workspace --all-features --profile ci \
            "${matrix[@]}" --status-level all --final-status-level all
          ;;
      esac
    else
      # Same matrix without nextest: exclude xylitol-tui (test-tui covers it).
      case "{{verbosity}}" in
        quiet)
          if ! out=$(cargo test -q --workspace --all-features --exclude xylitol-tui 2>&1); then
            printf '%s\n' "$out"
            exit 1
          fi
          ;;
        normal)
          cargo test --workspace --all-features --exclude xylitol-tui
          ;;
        verbose)
          cargo test -v --workspace --all-features --exclude xylitol-tui
          ;;
      esac
    fi

# Inner-loop tests for packages touched by the current diff (+ direct dependents).
# Not a gate: push/PR still run the full `just qa` matrix.
test-changed:
    $XYLITOL_PY scripts/dev_test_changed.py

# Regenerate configs/config.schema.json from the plugin section registry.
# Drift gate lives in kernel unit tests (via `just test`), not in qa-check-scripts.
gen-config-schema:
    cargo run -q -p xylitol-kernel --bin gen-config-schema

# Download WASI SDK 24 into ~/.local/share/wasi-sdk-24 (idempotent).
# The codemode guest build (build.rs / codemode-guest) needs it; see
# llmanspec/specs/agent-codemode (guest-wasm-source-build).
wasi-sdk:
    #!/usr/bin/env bash
    set -euo pipefail
    dest="${WASI_SDK_INSTALL_DIR:-$HOME/.local/share/wasi-sdk-24}"
    if [[ -x "$dest/bin/clang" && -x "$dest/bin/llvm-ar" && -d "$dest/share/wasi-sysroot" ]]; then
      echo "wasi-sdk 24 already installed: $dest"
    else
      case "$(uname -s)/$(uname -m)" in
        Linux/x86_64)  slug="x86_64-linux" ;;
        Linux/aarch64) slug="aarch64-linux" ;;
        Darwin/arm64)  slug="arm64-macos" ;;
        Darwin/x86_64) slug="x86_64-macos" ;;
        *) echo "unsupported platform $(uname -s)/$(uname -m); download WASI SDK 24 manually" >&2; exit 1 ;;
      esac
      url="https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-24/wasi-sdk-24.0-${slug}.tar.gz"
      echo "downloading $url"
      mkdir -p "$dest"
      tmp="$(mktemp)"
      trap 'rm -f "$tmp"' EXIT
      curl -fL --retry 5 --retry-all-errors -o "$tmp" "$url"
      tar -xzf "$tmp" -C "$dest" --strip-components=1
      echo "installed: $dest"
    fi
    rustup target add wasm32-wasip1
    echo
    echo "next: add to your shell profile -> export WASI_SDK_PATH=\"$dest\""

# Rebuild the rquickjs WASI guest and refresh the checked-in asset.
# Requires WASI SDK 24 (`just wasi-sdk`; `WASI_SDK_PATH=/path/to/wasi-sdk`).
codemode-guest:
    #!/usr/bin/env bash
    set -euo pipefail
    : "${WASI_SDK_PATH:?run 'just wasi-sdk' to install WASI SDK 24, then export WASI_SDK_PATH}"
    cd plugins/xylitol-official-plugin-codemode/guest
    CC_wasm32_wasip1="$WASI_SDK_PATH/bin/clang" \
      AR_wasm32_wasip1="$WASI_SDK_PATH/bin/llvm-ar" \
      CFLAGS_wasm32_wasip1="--sysroot=$WASI_SDK_PATH/share/wasi-sysroot" \
      cargo build --release --target wasm32-wasip1 --target-dir ../../../target/codemode-guest
    cp ../../../target/codemode-guest/wasm32-wasip1/release/xylitol_codemode_guest.wasm ../../../target/codemode-guest/guest.wasm

# Provider-safe MCP tool naming gate (registry SSOT + wire encode on all three APIs).
# Not live-network; safe in qa loops. Prefer this after changing MCP_PUBLIC_DELIMITER.
[arg('verbosity', pattern='quiet|normal|verbose')]
test-provider-safe-tool-names verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    # Note: justfile treats `(...)` specially — keep filter lists as space-separated strings.
    qflag=(); vflag=()
    case "{{verbosity}}" in
      quiet) qflag=(-q) ;;
      verbose) vflag=(-v) ;;
    esac
    runtime_filters="provider_safe_names::"
    sdk_filters="tool_name:: tool_wire::"
    mcp_filters="test_mcp_tool_adapter_name_format adapters_from_discovered_names"
    openai_filters="build_body_mcp_tool_names_are_provider_safe completions_mcp_tool_names_are_provider_safe"
    anthropic_filters="anthropic_mcp_tool_names_are_provider_safe"
    # ${arr[@]+"${arr[@]}"} keeps empty flag arrays safe under bash 3.2 + set -u.
    for f in $runtime_filters; do
      cargo test ${qflag[@]+"${qflag[@]}"} ${vflag[@]+"${vflag[@]}"} -p xylitol-runtime --lib --all-features -- "$f"
    done
    for f in $sdk_filters; do
      cargo test ${qflag[@]+"${qflag[@]}"} ${vflag[@]+"${vflag[@]}"} -p xylitol-plugin-sdk --lib --all-features -- "$f"
    done
    for f in $mcp_filters; do
      cargo test ${qflag[@]+"${qflag[@]}"} ${vflag[@]+"${vflag[@]}"} -p xylitol-official-plugin-mcp --lib --all-features -- "$f"
    done
    for f in $openai_filters; do
      cargo test ${qflag[@]+"${qflag[@]}"} ${vflag[@]+"${vflag[@]}"} -p xylitol-official-plugin-provider-openai --lib -- "$f"
    done
    for f in $anthropic_filters; do
      cargo test ${qflag[@]+"${qflag[@]}"} ${vflag[@]+"${vflag[@]}"} -p xylitol-official-plugin-provider-anthropic --lib -- "$f"
    done

# TUI end-to-end integration tests (layer 5: PTY/tmux). Slow + needs a real
# PTY and/or tmux; gated #[ignore] so they never run under the default `test`.
[arg('verbosity', pattern='quiet|normal|verbose')]
test-tui-e2e verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo test -q --test tui_e2e -- --ignored ;;
      normal)  cargo test --test tui_e2e -- --ignored ;;
      verbose) cargo test -v --test tui_e2e -- --ignored ;;
    esac

# TUI E2E — portable-pty driver only (no tmux needed).
[arg('verbosity', pattern='quiet|normal|verbose')]
test-tui-e2e-pty verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo test -q --test tui_e2e -- --ignored pty ;;
      normal)  cargo test --test tui_e2e -- --ignored pty ;;
      verbose) cargo test -v --test tui_e2e -- --ignored pty ;;
    esac

# TUI E2E — tmux driver only (requires the tmux binary on PATH).
[arg('verbosity', pattern='quiet|normal|verbose')]
test-tui-e2e-tmux verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo test -q --test tui_e2e -- --ignored tmux ;;
      normal)  cargo test --test tui_e2e -- --ignored tmux ;;
      verbose) cargo test -v --test tui_e2e -- --ignored tmux ;;
    esac

# Engine demos live in crates/xylitol-tui/justfile (just demo-tui there).

# Fail if package Palette hex diverges from DESIGN.md frontmatter.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-check-tui-tokens verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    args=(--check)
    if [[ "{{verbosity}}" == "verbose" ]]; then
      args+=(--verbose)
    fi
    "$XYLITOL_PY" scripts/check_tui_tokens.py "${args[@]}"

# Resolve cccc-rs: XYLITOL_CCCC_RS, PATH, .tools/, else cargo install (crates.io latest pin).
[private]
_cccc-bin:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ -n "${XYLITOL_CCCC_RS:-}" && -x "${XYLITOL_CCCC_RS}" ]]; then
      printf '%s' "${XYLITOL_CCCC_RS}"
    elif command -v cccc-rs >/dev/null; then
      command -v cccc-rs
    elif [[ -x .tools/bin/cccc-rs ]]; then
      printf '%s' .tools/bin/cccc-rs
    else
      cargo install cccc-rs-cli --version 0.4.0 --locked --root .tools >/dev/null
      printf '%s' .tools/bin/cccc-rs
    fi

# HARD: ath12 TUI entry coordinators. Thresholds = src/AGENTS.md「复杂度与体量」.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-check-complexity verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    bin="$(just _cccc-bin)"
    entries=(
      crates/xylitol-app-tui/src/host/mod.rs
      crates/xylitol-app-tui/src/layout/root/mod.rs
      crates/xylitol-app-tui/src/effects/mod.rs
      crates/xylitol-app-tui/src/bridge/mod.rs
    )
    if [[ "{{verbosity}}" == "quiet" ]]; then
      "$bin" --max-cognitive 32 --max-cyclomatic 27 "${entries[@]}" >/dev/null
    else
      "$bin" --max-cognitive 32 --max-cyclomatic 27 --table --min 8 "${entries[@]}"
    fi

# Soft complexity radar (cccc-rs top-cognitive). Not a hard gate.
[arg('verbosity', pattern='quiet|normal|verbose')]
complexity verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    bin="$(just _cccc-bin)"
    "$bin" --table --top-cognitive 20 --min 10 \
      --exclude='**/tests.rs' --exclude='**/tests/**' --exclude='**/harness.rs' \
      --exclude='**/examples/**' \
      src crates plugins
    echo "(cccc cognitive radar — HARD gate: qa-check-complexity; CRAP: just crap / crap-duplicates)"

[arg('verbosity', pattern='quiet|normal|verbose')]
crap-duplicates verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! command -v cargo-crap >/dev/null; then
      echo "error: cargo-crap not in PATH" >&2
      exit 1
    fi
    case "{{verbosity}}" in
      quiet)   cargo crap --workspace --duplicates --summary ;;
      normal)  cargo crap --workspace --duplicates --top 15 ;;
      verbose) cargo crap --workspace --duplicates ;;
    esac

crap-signals:
    #!/usr/bin/env bash
    set -euo pipefail
    ver="$(cargo crap --version | awk '{print $2}')"
    need="0.10.0"
    if [[ "$(printf '%s\n' "$need" "$ver" | sort -V | head -1)" != "$need" ]]; then
      echo "cargo-crap $ver: structural [signals] need ≥$need (crates.io); see .cargo-crap.toml stub." >&2
      exit 2
    fi
    cargo crap --workspace --format json >/dev/null
    echo "signals: run with [signals] enabled in .cargo-crap.toml (cargo-crap ≥0.10)"

# CRAP radar (complexity × untested code). Needs LCOV from llvm-cov ≥0.9.1 — not in `just qa`.
[private]
_cargo-llvm-cov-bin:
    #!/usr/bin/env bash
    set -euo pipefail
    need_min="0.9.1"
    if command -v cargo-llvm-cov >/dev/null; then
      have="$(cargo llvm-cov --version | awk '{print $2}')"
      if [[ "$(printf '%s\n' "$need_min" "$have" | sort -V | head -1)" == "$need_min" ]]; then
        exit 0
      fi
    fi
    cargo install cargo-llvm-cov --version "$need_min" --locked

# Same nextest matrix as `just test` (no xylitol-tui).
[arg('verbosity', pattern='quiet|normal|verbose')]
coverage-lcov verbosity=verbosity_default lcov="lcov.info":
    #!/usr/bin/env bash
    set -euo pipefail
    just _cargo-llvm-cov-bin >/dev/null
    unset CARGO_LLVM_COV_SHOW_ENV
    matrix=(-E 'not package(xylitol-tui)')
    lcov_path="{{lcov}}"
    if command -v cargo-nextest >/dev/null; then
      case "{{verbosity}}" in
        quiet)
          cargo llvm-cov nextest --workspace --all-features --profile ci \
            "${matrix[@]}" --lcov --output-path "$lcov_path" --show-progress none
          ;;
        normal|verbose)
          cargo llvm-cov nextest --workspace --all-features --profile ci \
            "${matrix[@]}" --lcov --output-path "$lcov_path"
          ;;
      esac
    else
      cargo llvm-cov test --workspace --all-features \
        --exclude xylitol-tui \
        --lcov --output-path "$lcov_path"
    fi

[arg('verbosity', pattern='quiet|normal|verbose')]
crap verbosity=verbosity_default lcov="lcov.info":
    #!/usr/bin/env bash
    set -euo pipefail
    lcov_path="{{lcov}}"
    if [[ ! -f "$lcov_path" ]]; then
      echo "error: missing $lcov_path — run: just coverage-lcov" >&2
      exit 1
    fi
    if ! command -v cargo-crap >/dev/null; then
      echo "error: cargo-crap not in PATH (cargo binstall cargo-crap | cargo install cargo-crap --locked)" >&2
      exit 1
    fi
    case "{{verbosity}}" in
      quiet)   cargo crap --workspace --lcov "$lcov_path" --summary ;;
      normal)  cargo crap --workspace --lcov "$lcov_path" --top 25 ;;
      verbose) cargo crap --workspace --lcov "$lcov_path" --min 10 ;;
    esac
    echo "(CRAP soft — not a qa hard gate; CI regression gate: .github/workflows/crap.yaml)"

# Single-package CRAP radar: package coverage + report, no baseline comparison.
# Local feedback only; CI still runs the full-workspace regression gate.
[arg('verbosity', pattern='quiet|normal|verbose')]
crap-package pkg verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! command -v cargo-crap >/dev/null; then
      echo "error: cargo-crap not in PATH (cargo binstall cargo-crap | cargo install cargo-crap --locked)" >&2
      exit 1
    fi
    just _cargo-llvm-cov-bin >/dev/null
    lcov_path="target/crap-{{pkg}}.info"
    mkdir -p target
    cargo llvm-cov nextest -p {{pkg}} --all-features --profile ci \
      --lcov --output-path "$lcov_path" --show-progress none
    case "{{verbosity}}" in
      quiet)   cargo crap -p {{pkg}} --lcov "$lcov_path" --summary ;;
      normal)  cargo crap -p {{pkg}} --lcov "$lcov_path" --top 25 ;;
      verbose) cargo crap -p {{pkg}} --lcov "$lcov_path" --min 10 ;;
    esac

# --- scripts/ QA checks -------------------------------------------------
# scripts/check_graph_anchors.py: graph anchor gate (warn mode; hard gaps visible).
# Convention (normative for this repo):
#   - scripts/check_*.py or scripts/check-*.py = non-mutating gate scripts.
#     Each MUST be reachable from `just qa` (via `qa-check-scripts` / deps).
#     Own `--verbose` for ok summaries; default silent success.
#   - Other scripts/ files (e.g. cleanup_*) are maintenance tools and MUST NOT
#     be required by `qa` (they may mutate the tree).
#
# Meta-gate: every check_* script path must appear in this justfile, and `qa`
# must depend on `qa-check-scripts-wired` + `qa-check-scripts`.
# Complexity HARD gate: `qa-check-complexity` (cccc-rs on ath12 entry mods).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-check-scripts-wired verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    # Recipe may span continued lines: `qa …: \` / `(dep) \` / …
    qa_hdr="$(awk '
      /^\[/ { next }
      /^qa([ :]|$)/ { grab=1 }
      grab {
        line=$0
        sub(/#.*/, "", line)
        print line
        if ($0 !~ /\\[[:space:]]*$/) exit
      }
    ' justfile)"
    if [[ "$qa_hdr" != *qa-check-scripts-wired* ]] || [[ "$qa_hdr" != *qa-check-scripts* ]]; then
        echo "error: just qa must list qa-check-scripts-wired and qa-check-scripts as dependencies" >&2
        echo "  got: $qa_hdr" >&2
        exit 1
    fi
    shopt -s nullglob
    files=(scripts/check_*.py scripts/check-*.py)
    if [[ "${#files[@]}" -eq 0 ]]; then
        echo "error: no scripts/check_*.py on disk; gate must not silently run zero checks" >&2
        exit 1
    fi
    body="$(awk '/^qa-check-scripts([ :]|$)/ {grab=1; next} grab {if ($0 ~ /^[ \t]/) print; else exit}' justfile)"
    if ! grep -Eq 'files=\(scripts/check_\*\.py scripts/check-\*\.py\)' <<<"$body" \
        || ! grep -Fq '"${files[@]}"' <<<"$body"; then
        echo "error: qa-check-scripts recipe must keep glob wiring:" >&2
        echo '  files=(scripts/check_*.py scripts/check-*.py) + iterate "${files[@]}"' >&2
        echo "  (explicit per-file whitelists fork from the glob and strand new checks)" >&2
        exit 1
    fi
    if [[ "{{verbosity}}" == "verbose" ]]; then
        echo "ok: qa-check-scripts keeps glob wiring over ${#files[@]} check script(s)"
    fi

# Run every scripts/check_*.py / check-*.py (prefer `--check` when supported).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-check-scripts verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    shopt -s nullglob
    files=(scripts/check_*.py scripts/check-*.py)
    if [[ "${#files[@]}" -eq 0 ]]; then
        if [[ "{{verbosity}}" == "verbose" ]]; then
            echo "ok: no scripts/check_*.py yet"
        fi
        exit 0
    fi
    extra=()
    if [[ "{{verbosity}}" == "verbose" ]]; then
      extra+=(--verbose)
    fi
    skip_list="${XYLITOL_SKIP_CHECKS:-}"
    for f in "${files[@]}"; do
        base="$(basename "$f")"
        if [[ -n "$skip_list" && " $skip_list " == *" $base "* ]]; then
            echo "qa-check-scripts: skipped $base (XYLITOL_SKIP_CHECKS)" >&2
            continue
        fi
        # ${arr[@]+…} 形态：bash 3.2（macOS 自带）在 `set -u` 下不将空数组当 unbound。
        if "$XYLITOL_PY" "$f" --help 2>/dev/null | grep -q -- '--check'; then
            "$XYLITOL_PY" "$f" --check ${extra[@]+"${extra[@]}"}
        else
            "$XYLITOL_PY" "$f" ${extra[@]+"${extra[@]}"}
        fi
    done

# Graph anchor gate for one llmanspec instance root (default repo root).
# Package roots can be checked separately, e.g.
#   just qa-graph-anchors crates/xylitol-tui strict
[arg('mode', pattern='warn|strict')]
qa-graph-anchors root="." mode="warn":
    $XYLITOL_PY scripts/check_graph_anchors.py --check --root "{{root}}" --mode {{mode}}

qa-graph-anchors-root:
    $XYLITOL_PY scripts/check_graph_anchors.py --check --root . --mode strict

qa-graph-anchors-packages:
    $XYLITOL_PY scripts/check_graph_anchors.py --check --root crates/xylitol-tui --mode strict
    $XYLITOL_PY scripts/check_graph_anchors.py --check --root plugins/xylitol-official-plugin-provider-openai --mode strict

# Native llman-sdd workspace anchor gate: root + package-level instances (strict).
qa-anchors:
    @llman-sdd validate --anchors --strict
    @llman-sdd validate --anchors --strict --directory crates/xylitol-tui
    @llman-sdd validate --anchors --strict --directory plugins/xylitol-official-plugin-provider-openai

# Regenerate the skill description brief tail from references/*.md frontmatter
# (drift gate: scripts/check_skill_description.py --check, wired via qa-check-scripts).
gen-skill-description:
    $XYLITOL_PY scripts/gen_skill_description.py

# Package TUI tests with default features (includes highlight) — layers 1–4.
[arg('verbosity', pattern='quiet|normal|verbose')]
test-tui verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)
        # Swallow pass/progress noise; print full output only on failure.
        # Kitty flag races are serialized inside with_kitty_protocol_active (keys.rs).
        if ! out=$(cargo test -q -p xylitol-tui 2>&1); then
          printf '%s\n' "$out"
          exit 1
        fi
        ;;
      normal)  cargo test -p xylitol-tui ;;
      verbose) cargo test -v -p xylitol-tui ;;
    esac

# Dangling BDD reachability runs only when .feature / tests/bdd changed.
# Dangling BDD reachability (needs the compiled bdd target; CI runs it in the test job).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-check-dangling verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    args=(--check)
    if [[ "{{verbosity}}" == "verbose" ]]; then
      args+=(--verbose)
    fi
    "$XYLITOL_PY" scripts/check_dangling_bdd.py "${args[@]}"

# T0 static gate: text hygiene + static checks only, no cargo build.
[arg('verbosity', pattern='quiet|normal|verbose')]
check-static verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    eval "$("$XYLITOL_PY" scripts/dev_plan.py --emit-env)"
    start=$(python3 -c 'import time;print(time.time())')
    skip="${XYLITOL_SKIP_CHECKS-$PLAN_SKIP_CHECKS}"
    just qa-fmt-check {{verbosity}}
    just qa-check-tui-tokens {{verbosity}}
    just qa-check-complexity {{verbosity}}
    just qa-check-scripts-wired {{verbosity}}
    XYLITOL_SKIP_CHECKS="$skip" just qa-check-scripts {{verbosity}}
    just qa-spec-validate {{verbosity}}
    case "{{verbosity}}" in
      quiet) prek -q run --all-files ;;
      *)     prek run --all-files ;;
    esac
    end=$(python3 -c 'import time;print(time.time())')
    python3 -c "print('check-static: %.1fs tier=%s dangling=%s' % ($end-$start, '$PLAN_TIER', '$PLAN_DANGLING'))"

# Escalates to `just qa` on root-level or BDD-surface diffs.
# T1 inner loop: static gate + workspace clippy + nextest/doc-test for changed packages.
[arg('verbosity', pattern='quiet|normal|verbose')]
check-quick verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    eval "$("$XYLITOL_PY" scripts/dev_plan.py --emit-env)"
    echo "check-quick: tier=$PLAN_TIER packages='$PLAN_PACKAGES' reasons=$PLAN_REASONS" >&2
    if [[ "$PLAN_TIER" == "full" ]]; then
      exec just qa {{verbosity}}
    fi
    just check-static {{verbosity}}
    if [[ "$PLAN_TIER" == "static" ]]; then
      exit 0
    fi
    start=$(python3 -c 'import time;print(time.time())')
    read -r -a pkgs <<< "$PLAN_PACKAGES"
    pkg_flags=()
    for p in ${pkgs[@]+"${pkgs[@]}"}; do
      pkg_flags+=(-p "$p")
    done
    export CARGO_BUILD_WARNINGS=deny
    cargo clippy -q --workspace --all-features --all-targets --message-format=short -- -D warnings
    cargo nextest run --all-features --profile agent ${pkg_flags[@]+"${pkg_flags[@]}"} \
      --show-progress none --cargo-quiet --success-output never
    for p in ${pkgs[@]+"${pkgs[@]}"}; do
      cargo test -q --doc --all-features -p "$p"
    done
    end=$(python3 -c 'import time;print(time.time())')
    python3 -c "print('check-quick: cargo phase %.1fs' % ($end-$start))"

# Unified daily / PR gate (no TUI layer-5 E2E — needs PTY/tmux).
# Order: fmt → clippy → workspace tests → package TUI harness →
# docs (qa-doc-check + qa-doc-test) → DESIGN tokens → scripts/check_*
# (incl. check_uncomment: uncomment --check --changed-lines only) →
# prek (text-hygiene-only hooks; cargo gates never in prek — see AGENTS.md).
# Default verbosity=quiet (agent-friendly). Pass `normal` / `verbose` for humans.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa verbosity=verbosity_default: \
    (qa-fmt-check verbosity) \
    (lint verbosity) \
    (test verbosity) \
    (test-tui verbosity) \
    (qa-doc-check verbosity) \
    (qa-doc-test verbosity) \
    (qa-check-tui-tokens verbosity) \
    (qa-check-complexity verbosity) \
    (qa-check-scripts-wired verbosity) \
    (qa-check-scripts verbosity) \
    (qa-graph-anchors-root) \
    (qa-graph-anchors-packages) \
    (qa-spec-validate verbosity)
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)
        prek -q run --all-files
        ;;
      normal)
        echo "All checks passed!"
        prek run --all-files
        ;;
      verbose)
        echo "All checks passed!"
        prek -v run --all-files
        ;;
    esac

# SDD contract sweep: strict validate (part of `just qa`) + review counters.
sdd:
    @llman-sdd validate --all --strict
    @just qa-anchors
    @llman-sdd review

# Specs/change validate (wired into `just qa`; deterministic, no network).
# Structural validate stays non-strict: warnings (unchecked tasks, specs-not-landed)
# stay visible without red-ing an in-flight change. `just sdd` / change archive keep
# strict; native anchors run strict via qa-anchors.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-spec-validate verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    # CI static 作业安装 llman-sdd@0.14.0：有则结构校验与锚点门禁强制（失败即红），
    # 本地缺失则显式跳过并说明——spec 行为完整性由 qa 内 BDD/tests 全量闸兜底。
    if ! command -v llman-sdd >/dev/null 2>&1; then
      echo "qa-spec-validate: skipped (llman-sdd 未安装；CI 由 BDD/test 闸兜底)"
      exit 0
    fi
    if [[ "{{verbosity}}" == "quiet" ]]; then
      llman-sdd validate --all | tail -n 8
    else
      llman-sdd validate --all
    fi
    just qa-anchors

# Full gate including TUI layer-5 E2E (portable-pty + tmux; #[ignore]).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-e2e verbosity=verbosity_default: (qa verbosity) (test-tui-e2e verbosity)
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ "{{verbosity}}" != "quiet" ]]; then
      echo "qa-e2e passed!"
    fi

alias check := qa
alias ci := qa

# qa-fmt-check only (cargo fmt covers all crates regardless of features).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-fmt-check verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   cargo fmt -q --all -- --check ;;
      normal)  cargo fmt --all -- --check ;;
      verbose) cargo fmt -v --all -- --check ;;
    esac

# --- Dev CPU profiling suite (c1520; maintenance; NOT in qa) ---
# Needs: samply, tmux, perf_event_paranoid<=1
#   echo 1 | sudo tee /proc/sys/kernel/perf_event_paranoid
# Build-only: `python3 scripts/profile_tui_suite.py --build`.
# Summarize: `python3 scripts/summarize_samply_profile.py <run-dir> --addr2line ./target/release/xylitol`.

# Run Fake/tmux scenarios A–E (or subset). Writes target/profile/<run-id>/.
#   just profile-suite
#   just profile-suite "A,D" 15
# c1505 T0d (long history + stream): python3 scripts/profile_tui_suite.py --scenarios E --b-pairs 400 --duration 20 --run-id e-hist-400
profile-suite scenarios="A,B,C,D" duration="20":
    python3 scripts/profile_tui_suite.py --build --scenarios {{scenarios}} --duration {{duration}}

# --- Observability / provider-trace inspect (maintenance; not in qa) ---
# Token-efficient summaries. Skill: xylitol-dev (references/observability.md).
# Filters (--since / --request-id / --turn-id) and rarer subcommands
# (requests / turns / lag / lifecycle / channel): pass via the python CLI, e.g.
#   python3 scripts/inspect_provider_trace.py requests -n 8

obs-summary:
    python3 scripts/inspect_provider_trace.py summary

# Prefer positional: `just obs-recent 80` (Just 1.57 treats `n=80` as a literal arg value).
obs-recent n="40":
    #!/usr/bin/env bash
    set -euo pipefail
    n="{{n}}"; n="${n#n=}"
    python3 scripts/inspect_provider_trace.py recent -n "$n"

# Spinner / host-loop freeze breadcrumbs in xylitol.log (target xylitol::lag).
# Repro: XYLITOL_DEBUG=1 or RUST_LOG=xylitol::lag=info,xylitol=warn — then submit a prompt
# while MCP is still connecting; run `just obs-tui-lag` and look for host_run_await /
# rebuild_system_prompt lines ≥80ms.
obs-tui-lag n="80" LOG="":
    #!/usr/bin/env bash
    set -euo pipefail
    log="${LOG:-${XYLITOL_AGENT_DIR:-$HOME/.xylitol}/logs/xylitol.log}"
    if [[ ! -f "$log" ]]; then
      echo "missing log: $log" >&2
      echo "hint: XYLITOL_DEBUG=1 cargo run …  (or RUST_LOG=xylitol::lag=info)" >&2
      exit 1
    fi
    echo "# $log (last {{n}} xylitol::lag lines)"
    rg -n "xylitol::lag|xylitol::wheel|host_run_await|host_drain_pending|host_mcp_poll|rebuild_system_prompt|run_ensure_session|run_load_history|run_build_tool_schemas|host_tick|host_wheel_paint|host_step_paint" "$log" | tail -n "{{n}}"

# --- Documentation ---

# Build API docs (cargo doc) and open in browser.
doc:
    RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --all-features --open

# Check API docs build without warnings.
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-doc-check verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)   RUSTDOCFLAGS='-D warnings' cargo doc -q --no-deps --all-features ;;
      normal)  RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --all-features ;;
      verbose) RUSTDOCFLAGS='-D warnings' cargo doc -v --no-deps --all-features ;;
    esac

# Run doc tests (verify /// examples compile).
[arg('verbosity', pattern='quiet|normal|verbose')]
qa-doc-test verbosity=verbosity_default:
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{verbosity}}" in
      quiet)
        if ! out=$(cargo test -q --doc --all-features 2>&1); then
          printf '%s\n' "$out"
          exit 1
        fi
        ;;
      normal)  cargo test --doc --all-features ;;
      verbose) cargo test -v --doc --all-features ;;
    esac

# Eval harness unit tests (no Docker/network).
eval-test:
    #!/usr/bin/env bash
    set -euo pipefail
    cd tools/eval
    uv run --extra dev pytest -m "not integration"

# Run the single representative DeepSWE task (xylitol, N=3).
eval-one:
    #!/usr/bin/env bash
    set -euo pipefail
    : "${MAGPIE_GATEWAY_URL:?MAGPIE_GATEWAY_URL is required}"
    harbor_bin="${HARBOR_BIN:-/tmp/harbor-venv/bin/harbor}"
    env_file="${MAGPIE_HARBOR_ENV_FILE:-/tmp/magpie-harbor.env}"
    task="actionlint-action-pinning-lint"
    task_dir="/tmp/deep-swe/tasks/${task}"
    [[ -x "${harbor_bin}" ]] || { echo "error: Harbor not found at ${harbor_bin}" >&2; exit 1; }
    [[ -d "${task_dir}" ]] || { echo "error: missing ${task_dir}" >&2; exit 1; }
    [[ -x target/eval-bin/xylitol-linux-x86_64-musl ]] || {
      echo "error: missing target/eval-bin/xylitol-linux-x86_64-musl; run tools/eval/scripts/build_linux_musl.sh" >&2
      exit 1
    }
    if [[ ! -f "${env_file}" ]]; then
      : "${MAGPIE_GATEWAY_KEY:?MAGPIE_GATEWAY_KEY is required to create ${env_file}}"
      umask 077
      printf 'MAGPIE_GATEWAY_URL=%s\nMAGPIE_GATEWAY_KEY=%s\n' "${MAGPIE_GATEWAY_URL}" "${MAGPIE_GATEWAY_KEY}" > "${env_file}"
      chmod 600 "${env_file}"
    fi
    export DOCKER_BUILDKIT=0 COMPOSE_DOCKER_CLI_BUILD=0 DOCKER_DEFAULT_PLATFORM=linux/amd64
    HARBOR_BIN="${harbor_bin}" tools/eval/scripts/harbor_local.sh run \
      -p "${task_dir}" \
      -a xylitol_agent:XylitolAgent \
      -m openai/group/glm-5.3-flash \
      --ak binary=target/eval-bin/xylitol-linux-x86_64-musl \
      --ak max_steps_per_turn=80 --ak wall_seconds=1800 \
      --base-url "${MAGPIE_GATEWAY_URL}/v1" \
      --api-key-name MAGPIE_GATEWAY_KEY \
      --api-format openai_responses \
      --env-file "${env_file}" \
      --job-name "one-${task}" \
      -k 3 -n 3 -y

eval-smoke mode="":
    #!/usr/bin/env bash
    set -euo pipefail
    tools/eval/scripts/smoke.sh {{mode}}
