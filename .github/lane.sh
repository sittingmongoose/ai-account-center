set -u
curl -fsSL https://bun.sh/install > /tmp/bun-install.sh 2>/dev/null
bash /tmp/bun-install.sh > /tmp/bun-install.log 2>&1
export PATH="$HOME/.bun/bin:$PATH"
bun --version || { echo "BUN no bun"; exit 1; }
git checkout 6ec2f3e92 -- scripts/github/gh-test
bun test tests/unit/scripts/github/gh-test.test.ts > /tmp/old.log 2>&1
old=$?
echo "BUN old script exit $old"
grep -E '\(fail\)' /tmp/old.log | head -12
head -4 /tmp/old.log
git checkout HEAD -- scripts/github/gh-test
bun test tests/unit/scripts/github/ > /tmp/new.log 2>&1
new=$?
echo "BUN new script exit $new"
tail -6 /tmp/new.log
grep -E '\(fail\)' /tmp/new.log | head -12
echo "BUN old=$old new=$new"
[ "$old" -ne 0 ] && [ "$new" -eq 0 ] && echo "BUN red first, green after" && exit 0
exit 1
