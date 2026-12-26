set -uo pipefail
fail=0
echo "== cargo fmt --all -- --check"
cargo fmt --all -- --check || fail=1
echo "== failures so far: $fail"
echo "== cargo clippy -p aac-http --all-targets --locked -- -D warnings"
cargo clippy -p aac-http --all-targets --locked -- -D warnings || fail=1
echo "== failures so far: $fail"
echo "== cargo test --locked -p aac-http --test it public_auth_endpoints"
cargo test --locked -p aac-http --test it public_auth_endpoints || fail=1
echo "== failures so far: $fail"
echo "== cargo test --locked -p aac-http --lib public_auth::"
cargo test --locked -p aac-http --lib public_auth:: || fail=1
echo "== failures so far: $fail"
echo "== cargo test --locked -p aac-web session::"
cargo test --locked -p aac-web session:: || fail=1
echo "== failures so far: $fail"
exit $fail
