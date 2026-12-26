set -u
PY=$(command -v python3 || command -v python)
export CARGO_TERM_COLOR=never CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
KEYS=crates/aac-http/src/public_auth/native_owners/lifecycle_keys.rs
T_GOES=public_auth::native_owners::lifecycle_remove::tests::a_removal_waits_for_a_busy_key_folder_and_goes_through
T_HELD=public_auth::native_owners::lifecycle_remove::tests::a_removal_held_past_the_wait_fails_and_changes_nothing
T_LOG=public_auth::native_owners::lifecycle_remove::tests::a_failed_removal_names_its_reason_in_the_log_and_no_key
T_LOAD=public_auth::native_owners::lifecycle_remove::tests::a_failed_removal_keeps_the_wallet_session_and_a_committed_one_deletes_it
BROKEN=0

cat > red.py <<'P'
path = 'crates/aac-http/src/public_auth/native_owners/lifecycle_keys.rs'
text = open(path, encoding='utf-8', newline='').read()
old = '''            aac_files::wait_while_busy(aac_files::WITHIN, || {
                owners.claim(rows, "account-keys", &root, Some(name.as_str()))
            })
            .map_err(|_| Failure::KeyStore)'''
new = '''            owners
                .claim(rows, "account-keys", &root, Some(name.as_str()))
                .map_err(|_| Failure::KeyStore)'''
assert text.count(old) == 1, 'the waiting key claim is not where this lane expects it'
open(path, 'w', encoding='utf-8', newline='').write(text.replace(old, new))
print('SAID red: the key folder claim gives up at once again')
P

cat > bin.py <<'P'
import json
for line in open('built.json', encoding='utf-8'):
    row = json.loads(line)
    if row.get('executable') and row.get('target', {}).get('name') in ('aac_http', 'aac-http') and row['profile']['test']:
        print(row['executable'])
P

build() {
  cargo test --locked -p aac-http --lib --no-run --message-format=json > built.json 2> build.err || {
    grep -a 'rendered' built.json | tail -2 | cut -c1-1500
    tail -20 build.err
    return 1
  }
  "$PY" bin.py | head -1 | tr '\\' '/' | tr -d '\r'
}

run_test() {
  ( cd crates/aac-http && "$BIN" --exact "$1" --nocapture 2>&1 ) | grep -a 'test result' | head -1
}

"$PY" red.py || exit 1
BIN=$(build) || exit 1
[ -n "$BIN" ] || { echo 'KEYLOCK no test binary'; exit 1; }
echo 'KEYLOCK red: the folder is held while the key is removed'
RED_GOES=$(run_test "$T_GOES")
echo "KEYLOCK red goes-through: ${RED_GOES:-no result}"
RED_HELD=$(run_test "$T_HELD")
echo "KEYLOCK red held-past-the-limit: ${RED_HELD:-no result}"
RED_LOG=$(run_test "$T_LOG")
echo "KEYLOCK red log: ${RED_LOG:-no result}"

git checkout -- "$KEYS" || exit 1
BIN=$(build) || exit 1
[ -n "$BIN" ] || { echo 'KEYLOCK no test binary after the restore'; exit 1; }
echo 'KEYLOCK after: the change goes through once the lock is free'
AFTER_GOES=$(run_test "$T_GOES")
echo "KEYLOCK after goes-through: ${AFTER_GOES:-no result}"
AFTER_HELD=$(run_test "$T_HELD")
echo "KEYLOCK after held-past-the-limit: ${AFTER_HELD:-no result}"
AFTER_LOG=$(run_test "$T_LOG")
echo "KEYLOCK after log: ${AFTER_LOG:-no result}"

case "$RED_GOES" in *FAILED*) ;; *) echo 'KEYLOCK BAD the removal did not fail at once before the fix'; BROKEN=1 ;; esac
case "$AFTER_GOES" in *"1 passed"*) ;; *) echo 'KEYLOCK BAD the removal did not go through after the fix'; BROKEN=1 ;; esac
case "$AFTER_HELD" in *"1 passed"*) ;; *) echo 'KEYLOCK BAD the held removal did not fail and change nothing'; BROKEN=1 ;; esac
case "$AFTER_LOG" in *"1 passed"*) ;; *) echo 'KEYLOCK BAD the failed removal did not name its reason in the log'; BROKEN=1 ;; esac

echo 'KEYLOCK load: the removal that shares the folder with the sweep, 480 repeats'
cat > burn.py <<'P'
import time
end = time.time() + 600
while time.time() < end:
    pass
P
BURN=""
for n in $(seq 1 16); do
  "$PY" burn.py &
  BURN="$BURN $!"
done
( cd crates/aac-http && mkdir -p ../../loops && \
  for lane in $(seq 1 12); do
    ( for n in $(seq 1 40); do "$BIN" --exact "$T_LOAD" > "../../loops/$lane-$n.txt" 2>&1 || true; done ) &
  done
  wait )
for pid in $BURN; do kill "$pid" 2>/dev/null; done
RAN=$(ls loops | wc -l)
PASSED=$(grep -l 'test result: ok. 1 passed' loops/*.txt | wc -l)
FAILED=$(grep -l 'test result: FAILED' loops/*.txt | wc -l)
echo "KEYLOCK ran $RAN passed $PASSED failed $FAILED"
grep -ah 'panicked at\|already active' loops/*.txt | cut -c1-200 | sort | uniq -c | head -20 | sed 's/^/KEYLOCK /'
[ "$RAN" -ge 480 ] || { echo "KEYLOCK BAD only $RAN repeats ran"; BROKEN=1; }
[ "$FAILED" -eq 0 ] || { echo "KEYLOCK BAD $FAILED of $RAN repeats failed"; BROKEN=1; }

if [ "$BROKEN" -eq 0 ]; then
  echo 'KEYLOCK the experiment was carried out: red before, green after, 0 failed under load'
fi
exit "$BROKEN"
