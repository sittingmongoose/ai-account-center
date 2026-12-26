set -uo pipefail
fail=0
for crate in aac-http aac-store; do
  cargo test -p $crate rev3_f6 > /tmp/f6-$crate.log 2>&1
  code=$?
  echo "== $crate EXIT $code"
  if grep -q "^failures:$" /tmp/f6-$crate.log; then
    sed -n '/^failures:$/,$p' /tmp/f6-$crate.log | head -80
  else
    grep -E "^(error|warning: unused)" -A 4 /tmp/f6-$crate.log | head -60
    tail -25 /tmp/f6-$crate.log
  fi
  [ $code -ne 0 ] && fail=1
done
exit $fail
