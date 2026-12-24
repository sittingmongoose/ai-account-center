set -euo pipefail
cargo fmt --all -- --check
cargo clippy --locked --all-targets -p aac-agent -p aac-http -- -D warnings
cargo test --locked -p aac-agent --test codex_renew
cargo test --locked -p aac-http codex_renewal
cargo test --locked -p aac-agent -p aac-http
cargo run --locked -q -p aac-xtask -- check inventory
cargo run --locked -q -p aac-xtask -- check docs
cargo run --locked -q -p aac-xtask -- check one-file-policy
echo LANE-C-OK
