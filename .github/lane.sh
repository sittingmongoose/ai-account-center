set -u
export CARGO_INCREMENTAL=1
(cargo test --locked --manifest-path native/aac-usage/Cargo.toml --no-fail-fast > scan.log 2>&1; echo "scan exit $?" >> scan.log) &
cargo test --locked -p aac-agent --lib --no-fail-fast -- signin_session --show-output > agent.log 2>&1
echo "agent exit $?"
grep -E "^(REV2|R1) |^error|panicked at|^test result" agent.log | head -40
grep -E "^error" -A9 agent.log | head -50
grep -E "^test .*(rev2_|r1_|FAILED)" agent.log | sed 's/^/RESULT-REPAIR /'
wait
grep -E "^scan exit|^error|panicked at|^REV2" scan.log | head -20
grep -cE "^test .* ok$" scan.log | sed 's/^/RESULT-REPAIR scanner tests ok: /'
grep -E "^test .*(rev2_|FAILED)" scan.log | sed 's/^/RESULT-REPAIR /'
exit 0
