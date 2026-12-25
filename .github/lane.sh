set -euo pipefail
export CARGO_TERM_COLOR=never
cargo test -p aac-views -p aac-store --no-run 2>&1 | tail -40
cargo test -p aac-http -p aac-xtask --no-run 2>&1 | tail -40
echo RESULT compile-lane-done
