set -u
D() { echo "AGYDATA $*"; }
curl -fsSL https://antigravity.google/cli/install.sh -o /tmp/agy-install.sh > /dev/null 2>&1
bash /tmp/agy-install.sh > /dev/null 2>&1
AGY="$HOME/.local/bin/agy"
[ -x "$AGY" ] || { D binary "not found"; exit 0; }
D version "$("$AGY" --version 2>&1 | head -1)"
strings "$AGY" 2>/dev/null | grep -E '^AGY[A-Z0-9_]+$' | sort -u | head -20 | while IFS= read -r l; do D env-var "$l"; done
strings "$AGY" 2>/dev/null | grep -i -E 'oauth-token|antigravity-oauth|credentials\.json|antigravity-cli' | sort -u | head -20 | while IFS= read -r l; do D path-string "$l"; done
strings "$AGY" 2>/dev/null | grep -i -E 'keychain not found|SecKeychain|kSecClass|errSec' | sort -u | head -20 | while IFS= read -r l; do D keychain-string "$l"; done
"$AGY" --help > /tmp/agy-help.out 2>&1
D help "exit $?"
head -40 /tmp/agy-help.out | while IFS= read -r l; do D help "out $l"; done
"$AGY" usage --help > /tmp/agy-usage-help.out 2>&1
D usage-help "exit $?"
head -30 /tmp/agy-usage-help.out | while IFS= read -r l; do D usage-help "out $l"; done
D done "$(date -u)"
exit 0
