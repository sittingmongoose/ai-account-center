set -u
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0
run() {
  label=$1; shift
  out=$("$@" 2>&1)
  code=$?
  printf '%s\n' "$out" | grep -E '^warning: |^  --> |^error|^test result|FAILED|panicked at|^---- |^the dashboard|^thread ' | head -80
  if [ "$code" -eq 0 ]; then echo "RESULT $label ok"; else printf '%s\n' "$out" | tail -60; echo "RESULT $label failed ($code)"; fi
}
run agent-unit cargo test --locked -p aac-agent --lib agy_banked
run agent-read cargo test --locked -p aac-agent --test agy_banked
run http-host cargo test --locked -p aac-http --lib antigravity_host
run http-banked cargo test --locked -p aac-http --lib account_usage::banked
run http-producer cargo test --locked -p aac-http --lib account_usage::producer::antigravity
run http-agy cargo test --locked -p aac-http --lib antigravity_agy
run http-check cargo check --locked -p aac-http --tests
run views-details cargo test --locked -p aac-views --lib home::details
run views-banked cargo test --locked -p aac-views --test home_antigravity_banked
run views-expired cargo test --locked -p aac-views --test home_expired_antigravity
run http-it cargo test --locked -p aac-http --test it antigravity
exit 0
