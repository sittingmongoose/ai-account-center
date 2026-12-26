set -u
export CARGO_TERM_COLOR=never CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
FIXTURE='crates/aac-agent/src/signin_session/startup_tests.rs'
BACKUP='/tmp/startup_tests.rs.bak'
cargo test --locked -p aac-agent --lib --no-run --message-format=json > built.json 2> build.err || {
  tail -20 build.err
  echo "RELAY build failed"
  exit 1
}
BIN=$(python3 -c "
import json
found = ''
for line in open('built.json', encoding='utf-8'):
    row = json.loads(line)
    if row.get('executable') and row.get('target', {}).get('name') in ('aac_agent', 'aac-agent') and row['profile']['test']:
        found = row['executable']
print(found)
")
[ -n "$BIN" ] || { echo "RELAY no test binary"; exit 1; }
echo "RELAY binary $BIN"
TEST='signin_session::startup_tests::a_stop_while_the_relay_is_starting_is_a_seen_end'

for i in $(seq 1 8); do
  ( while :; do :; done ) &
done
BURNERS=$(jobs -p)

started=$(python3 -c 'import time; print(time.time())')
ran=0; failed=0
for i in $(seq 1 300); do
  if "$BIN" --exact "$TEST" --test-threads=1 > run.log 2>&1; then
    ran=$((ran + 1))
  else
    failed=$((failed + 1))
    tail -20 run.log
  fi
done
ended=$(python3 -c 'import time; print(time.time())')
kill $BURNERS 2>/dev/null
longest=$(python3 -c "print(round(($ended - $started) / 300, 3))")
echo "RELAY ran $ran failed $failed mean $longest s each"
[ "$failed" -eq 0 ] || exit 1

cp "$FIXTURE" "$BACKUP"
python3 - <<'P'
path = 'crates/aac-agent/src/signin_session/startup_tests.rs'
text = open(path, encoding='utf-8').read()
old = """            "import os, socket\\n",
            "_relay = socket.create_connection(\\n",
            "    ('127.0.0.1', int(os.environ['AAC_RELAY_STARTING_PORT']))\\n",
            ")\\n",
            "_relay.recv(1)\\n","""
new = """            "import os\\n","""
assert text.count(old) == 1, 'the fixture is not where this lane expects it'
open(path, 'w', encoding='utf-8').write(text.replace(old, new))
P
cargo test --locked -p aac-agent --lib --no-run > rebuild.log 2>&1 || { tail -20 rebuild.log; echo "RELAY rebuild failed"; exit 1; }
started=$(python3 -c 'import time; print(time.time())')
"$BIN" --exact "$TEST" --test-threads=1 > silent.log 2>&1
code=$?
ended=$(python3 -c 'import time; print(time.time())')
elapsed=$(python3 -c "print(round($ended - $started, 1))")
cp "$BACKUP" "$FIXTURE"
rm -f /tmp/startup_tests.rs.bak
echo "RELAY silent relay ended $code after ${elapsed}s"
grep -E 'panicked|the relay is starting' silent.log | head -3
[ "$code" -ne 0 ] || { echo "RELAY the test passed with no relay connecting"; exit 1; }
python3 -c "import sys; sys.exit(0 if $elapsed < 60 else 1)" || { echo "RELAY the silent relay did not end quickly: ${elapsed}s"; exit 1; }
echo "RELAY ok"
