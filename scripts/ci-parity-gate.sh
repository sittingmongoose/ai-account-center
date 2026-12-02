#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

if [[ "${CCS_SKIP_PREPUSH_GATE:-}" == "1" ]]; then
  echo "[i] Skipping pre-push CI parity gate (CCS_SKIP_PREPUSH_GATE=1)."
  exit 0
fi

if [[ ! -f package.json || ! -f web-dashboard/leptos/Cargo.toml ]]; then
  echo "[X] Missing product package or Leptos dashboard source in this worktree."
  echo "    Ensure you are in a valid AI Account Center repository/worktree before pushing."
  exit 1
fi

TRACKED_PLANS="$(git ls-files -- plans)"
if [[ -n "$TRACKED_PLANS" ]]; then
  echo "[X] Tracked files found under plans/."
  echo "    plans/ is workspace-only and must stay ignored."
  while IFS= read -r tracked_path; do
    echo "    $tracked_path"
  done <<< "$TRACKED_PLANS"
  echo "    Remove them from the index with: git rm -r --cached plans"
  exit 1
fi

CURRENT_BRANCH="$(git rev-parse --abbrev-ref HEAD)"
if [[ -z "$CURRENT_BRANCH" || "$CURRENT_BRANCH" == "HEAD" ]]; then
  echo "[i] Detached HEAD detected. Running source checks without a branch ancestry check."
fi

# The current product source branch is also the default push target. A PR can
# explicitly select another base without assuming historical main/dev lanes.
BASE_BRANCH="${CCS_PR_BASE:-$CURRENT_BRANCH}"

echo "[i] Pre-push CI parity gate"
echo "    branch: $CURRENT_BRANCH"
echo "    base:   $BASE_BRANCH"

if [[ "$BASE_BRANCH" != "HEAD" ]] && git ls-remote --exit-code --heads origin "$BASE_BRANCH" >/dev/null 2>&1; then
  git fetch origin "$BASE_BRANCH" --quiet
fi
if git show-ref --verify --quiet "refs/remotes/origin/$BASE_BRANCH"; then
  if ! git merge-base --is-ancestor "origin/$BASE_BRANCH" HEAD; then
    echo "[X] Branch '$CURRENT_BRANCH' is behind origin/$BASE_BRANCH."
    echo "    Rebase or merge before pushing:"
    echo "    git pull --rebase origin $BASE_BRANCH"
    exit 1
  fi
fi

# Personal details (owner account names, computer names, home-network
# prefixes) must not come back into tracked files. Hash-based, about 2 s.
# The JS guard runs here, before the no-local-build exit, because the VM
# pre-push cannot build Rust; `check personal` runs the same policy on
# the landing gate and Push CI (guard_parity keeps the two in agreement).
node scripts/personal-detail-guard.js

# Child tests and Python imports use a private home and a clean environment.
prepare_test_fixture() {
  TEST_FIXTURE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/ai-account-center-parity.XXXXXX")"
  trap 'rm -rf "$TEST_FIXTURE_ROOT"' EXIT
  mkdir -p "$TEST_FIXTURE_ROOT/.ccs" "$TEST_FIXTURE_ROOT/.config" \
    "$TEST_FIXTURE_ROOT/.cache" "$TEST_FIXTURE_ROOT/.state"
}

run_fixture_check() {
  env -i PATH="$PATH" HOME="$TEST_FIXTURE_ROOT" USERPROFILE="$TEST_FIXTURE_ROOT" \
    CCS_HOME="$TEST_FIXTURE_ROOT" XDG_CONFIG_HOME="$TEST_FIXTURE_ROOT/.config" \
    XDG_CACHE_HOME="$TEST_FIXTURE_ROOT/.cache" XDG_STATE_HOME="$TEST_FIXTURE_ROOT/.state" \
    TMPDIR="${TMPDIR:-/tmp}" LANG="${LANG:-C.UTF-8}" TZ=UTC NODE_ENV=test \
    PYTHONDONTWRITEBYTECODE=1 "$@"
}

# Rust never compiles on the VM (ubuntuserver), nor on any machine that sets
# AAC_NO_LOCAL_RUST_BUILD=1. Every later step runs cargo there: build:server and
# perf:memory through `cargo run -p aac-xtask`, ui:validate through cargo fmt, and the
# test buckets through the build they need. So such a push stops here, after the source
# guards above, with a clear note instead of a cargo build (or a forced --no-verify).
# The full gate runs on the Nas1/1070ti landing host, and Push CI runs it plus
# `cargo test --workspace` on every push.
# precheck-m0-blind-T1: when this branch has no Rust change, the M0 spec steps below
# still run here against the installed main natives (dist/native/aac-http), so a
# catalog/table change cannot pass this gate and fail the landing gate. Any Rust
# change makes those natives stale, so the steps are then named precisely as
# NOT CHECKED instead of running against the wrong binaries. M0_BIN defaults to the
# installed natives; AAC_M0_NATIVE_BINARY only overrides it (the gate test uses it).
if [[ "$(hostname)" == "ubuntuserver" || "${AAC_NO_LOCAL_RUST_BUILD:-}" == "1" ]]; then
  M0_STEPS="the spec inventory, shared tables, number vectors, tray parity and public-contract replay (tests/spec/run.mjs)"
  M0_BIN="${AAC_M0_NATIVE_BINARY:-$ROOT_DIR/dist/native/aac-http}"
  if [[ -f "$M0_BIN" && -x "$M0_BIN" ]]; then
    if git show-ref --verify --quiet "refs/remotes/origin/$BASE_BRANCH"; then
      if [[ -z "$(git diff --name-only "origin/$BASE_BRANCH...HEAD" -- crates/ Cargo.toml Cargo.lock 2>/dev/null || true)" ]]; then
        echo "[i] No Rust change on this branch and installed natives exist ($M0_BIN); running M0 against them..."
        AAC_NO_LOCAL_RUST_BUILD=1 AAC_RUST_PUBLIC_BINARY="$M0_BIN" bun test tests/integration/web-server/m0-spec.test.ts
        if [[ -z "${AAC_XTASK_BINARY:-}" ]]; then
          echo "    One-file policy NOT CHECKED: no AAC_XTASK_BINARY was provided."
        fi
        echo "[OK] M0 passed against the installed natives; $M0_STEPS were checked here."
      else
        echo "[!] No local Rust builds on this machine ($(hostname)): $M0_STEPS and the build, cargo and test steps are NOT CHECKED here."
        echo "    This branch has a Rust change, so the installed natives would be stale; the landing gate builds them."
      fi
    else
      echo "[!] No local Rust builds on this machine ($(hostname)): $M0_STEPS and the build, cargo and test steps are NOT CHECKED here."
      echo "    The base branch is unknown, so a no-Rust-change branch cannot be proven; the landing gate checks everything."
    fi
  else
    echo "[!] No local Rust builds on this machine ($(hostname)): $M0_STEPS and the build, cargo and test steps are NOT CHECKED here."
    echo "    This checkout has no installed natives at $M0_BIN; run bun run build on a build host, or the landing gate checks everything."
  fi
  echo "    Checked: branch ancestry, plans/ and the personal-detail guard."
  if [[ -n "${AAC_XTASK_BINARY:-}" ]]; then
    prepare_test_fixture
    run_fixture_check "AAC_XTASK_BINARY=$AAC_XTASK_BINARY" AAC_NO_LOCAL_RUST_BUILD=1 bun run test:fast
  else
    echo "    Skipping the fast bucket: no AAC_XTASK_BINARY was provided."
  fi
  echo "    Skipping the slow bucket and build checks on this host."
  echo "    Run the full gate on the landing host (bun run validate:ci-parity on Nas1 or the 1070ti);"
  echo "    Push CI also runs it and cargo test --workspace after this push."
  echo "[OK] CI parity gate: all applicable checks passed."
  exit 0
fi
echo "[i] Running CI-parity local checks..."
# Personal details (owner account names, computer names, home-network prefixes) must not
# come back into tracked files. Hash-based, about 2 s; the policy is Rust (`check personal`).
cargo run --locked -q -p aac-xtask -- check personal
# `set -euo pipefail` above makes every step fail fast. Keep these commands
# explicit so parity drift is visible when CI changes.
bun run build:all
bun run ui:validate
# The history store's Rust crate (docs/store.md 9.4): format, lints, the crash-cut and
# corruption suites. The dashboard links it as a library, so there is no module to build.
# AAC_STORE_RUST=off skips it on a machine that may not run Rust builds.
if [[ "${AAC_STORE_RUST:-on}" == "off" ]]; then
  echo "[!] AAC_STORE_RUST=off: skipping the history store's Rust checks."
elif command -v cargo >/dev/null 2>&1; then
  bun run store:check
else
  echo "[!] cargo is not installed: skipping the history store's Rust checks."
fi

# The status readers' Rust crate (crates/aac-status): format, lints and the reader suites.
# The dashboard links it as a library, so there is no module to build. AAC_STATUS_RUST=off
# skips it on a machine that may not run Rust builds.
if [[ "${AAC_STATUS_RUST:-on}" == "off" ]]; then
  echo "[!] AAC_STATUS_RUST=off: skipping the status readers' Rust checks."
elif command -v cargo >/dev/null 2>&1; then
  bun run status:check
else
  echo "[!] cargo is not installed: skipping the status readers' Rust checks."
fi

# The Leptos dashboard crate (web-dashboard/leptos): clippy -D warnings on the
# pinned toolchain in that folder. AAC_LEPTOS_RUST=off skips it on a machine
# that may not run Rust builds.
if [[ "${AAC_LEPTOS_RUST:-on}" == "off" ]]; then
  echo "[!] AAC_LEPTOS_RUST=off: skipping the Leptos clippy check."
elif command -v cargo >/dev/null 2>&1; then
  (cd web-dashboard/leptos && cargo fmt --manifest-path Cargo.toml -- --check)
  (cd web-dashboard/leptos && cargo clippy --all-targets --locked -- -D warnings)
else
  echo "[!] cargo is not installed: skipping the Leptos clippy check."
fi

# The dashboard's own Rust unit tests (roster grouping, scoreboard readings) run on the host with the
# crate's pinned toolchain. ui:validate checks the crate's formatting and the node tests only, so
# without this step a stale Leptos expectation lands green. AAC_LEPTOS_RUST=off skips it on a machine
# that may not run Rust builds; the dashboard still builds from dist/ui.
if [[ "${AAC_LEPTOS_RUST:-on}" == "off" ]]; then
  echo "[!] AAC_LEPTOS_RUST=off: skipping the dashboard's Leptos Rust tests."
elif command -v cargo >/dev/null 2>&1; then
  ( cd web-dashboard/leptos && cargo test --lib --locked )
else
  echo "[!] cargo is not installed: skipping the dashboard's Leptos Rust tests."
fi

# Resolve the binary while Cargo can use the host's toolchain and target
# directory. Cargo reports the executable path even with a custom target dir.
XTASK_BINARY="${AAC_XTASK_BINARY:-}"
if [[ -z "$XTASK_BINARY" ]]; then
  XTASK_BINARY="$(
    cargo build --locked -p aac-xtask --bin aac-xtask --message-format=json-render-diagnostics |
      node -e '
        const output = require("node:fs").readFileSync(0, "utf8").trim();
        let executable;
        for (const line of output.split("\n").filter(Boolean)) {
          const event = JSON.parse(line);
          if (event.reason === "compiler-artifact" && event.target.name === "aac-xtask" && event.executable) {
            executable = event.executable;
            break;
          }
        }
        if (executable) {
          console.log(executable);
        } else {
          console.error("[X] Cargo did not report an aac-xtask executable.");
          process.exitCode = 1;
        }
      '
  )"
fi

# build:all must have produced the marker so the isolated slow run uses the built dist.
if [[ ! -f dist/build-info.json ]]; then
  echo "[X] build:all did not produce dist/build-info.json; the slow bucket requires built artifacts."
  exit 1
fi
prepare_test_fixture
run_fixture_check "AAC_XTASK_BINARY=$XTASK_BINARY" bun run test:fast
run_fixture_check "AAC_XTASK_BINARY=$XTASK_BINARY" bun run test:slow
case "$(uname -s)" in
  Linux|Darwin)
    run_fixture_check python3 macos-bar/Scripts/migration_check.py
    ;;
esac

# Optional memory budget check (Phase 4, step 1): opt-in with AAC_PERF_MEMORY=on
# on the Nas1 landing gate (5-minute poll exceeds the Push CI 5-minute add-on limit).
# Both stages: the quiet baseline and the realistic stage (collection features on against
# loopback stand-ins; config/memory-budget.json stages.realistic).
if [[ "${AAC_PERF_MEMORY:-off}" == "on" ]]; then
  bun run perf:memory
  bun run perf:memory --stage realistic
fi

echo "[OK] CI parity gate passed."
