set -u
say() { printf '%s\n' "$*"; }
code=0
run() {
  name="$1"; shift
  log=$(mktemp)
  if "$@" >"$log" 2>&1; then
    say "==== $name: exit 0"
  else
    say "==== $name: exit $?"
    code=1
  fi
  tail -25 "$log"
  grep -E '^(test .*FAILED|  left|  right|assertion|error\[|error:)' "$log" | head -12
  return 0
}
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0 || true
curl --fail --silent --show-error --location --retry 5 --retry-all-errors https://bun.com/install | bash -s "bun-v1.4.4" >/dev/null 2>&1
export PATH="$HOME/.bun/bin:$PATH"
bun install --frozen-lockfile >/dev/null 2>&1
run "the workspace's form" cargo fmt --all -- --check
run "the page crate's form" cargo fmt --manifest-path web-dashboard/leptos/Cargo.toml -- --check
run "the agent's own failover cases" cargo test -p aac-agent --lib failover:: -- --test-threads=1
run "the agent's sign-in cases" cargo test -p aac-agent --test codex_signin -- --test-threads=1
run "the agent's renewal cases" cargo test -p aac-agent --test codex_renew -- --test-threads=1
run "the producer's cases" cargo test -p aac-http --lib account_usage::producer
run "the route's cases" cargo test -p aac-http --test it codex_signin:: -- --test-threads=1
run "the specs" node tests/spec/run.mjs
run "the workspace's lint" cargo clippy --workspace --all-targets --locked -- -D warnings
git fetch --depth=1 origin land/dec25-signin
git checkout FETCH_HEAD -- crates/aac-agent/src
say "==== the agent's source is the release's now"
run "the Claude order case on the release's code" cargo test -p aac-agent --test codex_renew -- --test-threads=1 the_claude_reading_lists_the_shared_folder_first_whether_or_not_an_instance_writes_it
git checkout -- crates/aac-agent/src
say "==== the agent's source is the branch's again"
git status --short
exit $code
