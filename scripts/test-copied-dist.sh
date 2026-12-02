#!/usr/bin/env bash
# Run after a full build from the current commit. Only dist/ is copied to the new checkout.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
scratch_parent="${TMPDIR:-${RUNNER_TEMP:-${XDG_CACHE_HOME:-$HOME/.cache}}}"
mkdir -p "$scratch_parent"
scratch_parent="$(cd "$scratch_parent" && pwd)"
scratch="$(mktemp -d "$scratch_parent/aac-copied-dist.XXXXXX")"
trap 'rm -rf "${scratch:?}"' EXIT

git clone --quiet --shared --no-checkout "$root" "$scratch/checkout"
git -C "$scratch/checkout" checkout --quiet --detach "$(git -C "$root" rev-parse HEAD)"
cp -a "$root/dist" "$scratch/checkout/dist"
cd "$scratch/checkout"
test ! -e web-dashboard/public/sw-runtime.js

# Reuse the build checkout's Cargo target directory, even when it was configured as a relative path.
case "${CARGO_TARGET_DIR:-target}" in
  /*) ;;
  *) export CARGO_TARGET_DIR="$root/${CARGO_TARGET_DIR:-target}" ;;
esac

status=0
cargo run --locked -p aac-xtask -- ui-validate || status=1
cargo run --locked -p aac-xtask -- release stage "$scratch/stage" || status=1
if (( status != 0 )); then
  exit "$status"
fi
cmp dist/ui/sw-runtime.js "$scratch/stage/dist/ui/sw-runtime.js"
test ! -e web-dashboard/public/sw-runtime.js

# An earlier build may have left its generated runtime beside the public sources.
printf '%s\n' 'stale runtime from an earlier build' > web-dashboard/public/sw-runtime.js
cargo run --locked -p aac-xtask -- release stage "$scratch/stage-with-legacy-worker"
cmp dist/ui/sw-runtime.js "$scratch/stage-with-legacy-worker/dist/ui/sw-runtime.js"
test ! -e "$scratch/stage-with-legacy-worker/web-dashboard/public/sw-runtime.js"
