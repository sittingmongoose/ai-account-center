set -uo pipefail
case "$(uname -s)" in
  *NT*|MINGW*|MSYS*) count=20; load=2 ;;
  *) count=200; load=5 ;;
esac
echo "count=$count load=$load on $(uname -s)"
two_lab=analytics_writers::r77_codexscan_tests::r84_a_removed_settled_rollout_leaves_the_store_as_todays_absence_does
pids=""
for _ in $(seq 1 "$load"); do
  ( while :; do :; done ) &
  pids="$pids $!"
done
guard_runs=0
guard_passed=0
guard_failed=0
two_runs=0
two_passed=0
two_failed=0
for run in $(seq 1 "$count"); do
  out=$(cargo test --locked -p aac-http --lib "$guard" 2>&1)
  guard_runs=$((guard_runs + 1))
  if echo "$out" | grep -q "test result: ok. 1 passed"; then
    guard_passed=$((guard_passed + 1))
  else
    guard_failed=$((guard_failed + 1))
    echo "--- guard run $run of $count failed"
    echo "$out" | tail -10
  fi
  out=$(cargo test --locked -p aac-http --lib "$two_lab" 2>&1)
  two_runs=$((two_runs + 1))
  if echo "$out" | grep -q "test result: ok. 1 passed"; then
    two_passed=$((two_passed + 1))
  else
    two_failed=$((two_failed + 1))
    echo "--- two-lab run $run of $count failed"
    echo "$out" | tail -10
  fi
done
for pid in $pids; do kill "$pid" 2>/dev/null; done
echo "RESULT guard runs=$guard_runs passed=$guard_passed failed=$guard_failed"
echo "RESULT two-lab runs=$two_runs passed=$two_passed failed=$two_failed"
exit 0
