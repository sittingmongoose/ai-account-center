set -u
export CARGO_INCREMENTAL=1
cat > ../m.py <<'PY'
import sys, pathlib
J="crates/aac-agent/src/signin_session/journal.rs"; A="crates/aac-agent/src/agy_usage.rs"; F="crates/aac-files/src/lib.rs"; X="native/aac-usage/src/fsx.rs"
M={
"cancel-half-a-second":(J,"std::time::Duration = std::time::Duration::from_secs(5);","std::time::Duration = std::time::Duration::from_millis(500);"),
"write-waits-five-seconds":(J,"std::time::Duration = std::time::Duration::from_millis(500);","std::time::Duration = std::time::Duration::from_secs(5);"),
"read-once-before-the-wait":(J,"""        aac_files::wait_while_busy(within, || {
            let mut merged = wanted.clone();
            if let Some(existing) = self.read(id) {""","""        let before = self.read(id);
        aac_files::wait_while_busy(within, || {
            let mut merged = wanted.clone();
            if let Some(existing) = before.clone() {"""),
"agy-wrong-name":(A,'"AGY_CLI_FORCE_FILE_TOKEN_STORAGE";','"AGY_ACP_FORCE_FILE_STORAGE";'),
"agy-set-to-false":(A,'.env(AGY_FILE_TOKEN_STORAGE_ENV, "true")','.env(AGY_FILE_TOKEN_STORAGE_ENV, "false")'),
"waits-on-every-cause":(F,"Err(error) if error.cause == Cause::Busy && start.elapsed() < maximum => {","Err(_) if start.elapsed() < maximum => {"),
"home-as-written":(X,"if same_or_inside(&real, &[realpath(start)]) {","if same_or_inside(&real, &[start.to_path_buf()]) {"),
}
f,a,b=M[sys.argv[1]]
p=pathlib.Path(f); s=p.read_text(); n=s.count(a)
assert n==1,(sys.argv[1],n)
p.write_text(s.replace(a,b))
PY
python=$(command -v python3)
show() {
  echo "BROKEN $1: exit $2 $(grep -E '^test result' m.log | tr '\n' ' ')"
  grep -E "^error" -A8 m.log | head -20
  grep -E "^test .* FAILED" m.log | sort -u | sed "s/^/RESULT-BROKEN $1: /"
  grep -A4 "panicked at" m.log | head -20
}
agent() { cargo test --locked -p aac-agent --lib --no-fail-fast -- signin_session agy_usage antigravity_signin --skip rev2_ > m.log 2>&1; show $1 $?; }
files() { cargo test --locked -p aac-files --no-fail-fast > m.log 2>&1; show $1 $?; }
scan() { cargo test --locked --manifest-path native/aac-usage/Cargo.toml --no-fail-fast --test discovery --test readers -- --skip rev2_ > m.log 2>&1; show $1 $?; }
agent nothing; files nothing; scan nothing
for m in cancel-half-a-second write-waits-five-seconds read-once-before-the-wait agy-wrong-name agy-set-to-false; do
  $python ../m.py $m || { echo "NOT APPLIED $m"; continue; }
  agent $m; git checkout -q -- crates
done
$python ../m.py waits-on-every-cause && files waits-on-every-cause; git checkout -q -- crates
$python ../m.py home-as-written && scan home-as-written; git checkout -q -- native
echo "RESULT broken rules carried out"
exit 0
