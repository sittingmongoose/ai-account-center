set -u
cd native/aac-usage
cargo clippy --locked --all-targets -- -D warnings
