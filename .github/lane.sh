set -u
export CARGO_TERM_COLOR=never CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
fail=0
run() {
  echo "=== $*"
  "$@" > /tmp/green.log 2>&1
  code=$?
  grep -E 'test result|^failures:|panicked' /tmp/green.log | tail -4
  [ "$code" -eq 0 ] || { fail=1; echo "FAILED $*"; tail -20 /tmp/green.log; }
}
run cargo fmt --all --check
run cargo fmt --manifest-path native/aac-usage/Cargo.toml --check
run cargo test --locked -p aac-agent --lib --no-fail-fast r1_a_cancel_
run cargo test --locked -p aac-agent --lib --no-fail-fast failover::claude
run cargo test --locked -p aac-http --lib --no-fail-fast native_owners
run cargo test --locked -p aac-http --lib --no-fail-fast preferences
run cargo test --locked -p aac-status --lib --no-fail-fast reset
run cargo clippy --workspace --all-targets --locked -- -D warnings
bun install --frozen-lockfile > /tmp/buninstall.log 2>&1
echo "install $?"
bun test tests/unit/scripts/github/ > /tmp/bun.log 2>&1
code=$?
tail -12 /tmp/bun.log
[ "$code" -eq 0 ] || { fail=1; echo "FAILED bun"; grep -E '\(fail\)' /tmp/bun.log | head -20; }
echo "GREEN fail=$fail"
exit "$fail"
