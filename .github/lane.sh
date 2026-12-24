set -euo pipefail
rustc --version
cargo fmt --all -- --check
cargo clippy --locked --all-targets -p aac-agent -p aac-http -- -D warnings
cargo test --locked -p aac-agent --test codex_renew
cargo test --locked -p aac-http codex_renewal
