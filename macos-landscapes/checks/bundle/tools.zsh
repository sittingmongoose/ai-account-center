#!/bin/zsh
set -euo pipefail
tools=${0:A:h:h:h}/tools.zsh
work=$(mktemp -d "${TMPDIR:-/tmp}/AACLandscapes.tools.XXXXXXXX")
work=${work:A}
trap 'rm -rf "${work:?}"' EXIT
trap 'set +e; exit 130' HUP INT TERM

for file in home/.bun/bin/bun own/bun none/xcrun; do
  mkdir -p "$work/${file:h}"
  print -rl -- '#!/bin/sh' 'if [ -n "$DEVELOPER_DIR" ]; then exec /usr/bin/xcrun "$@"; fi' 'exit 72' > "$work/$file"
  chmod +x "$work/$file"
done
for xcode version in Xcode 27.9 Xcode-beta 27.10 Xcode-old 9.4; do
  mkdir -p "$work/installed/$xcode.app/Contents"
  plutil -create xml1 "$work/installed/$xcode.app/Contents/Info.plist"
  plutil -insert CFBundleShortVersionString -string "$version" "$work/installed/$xcode.app/Contents/Info.plist"
done

expect() {
  local answer
  answer=$(env -i HOME="$work/home" "${@:4}" /bin/zsh -f -c "set -euo pipefail; source '$tools'; $3" 2>&1) || answer+=" (ended with $?)"
  if [[ $answer != ${~2} ]]; then
    print -u2 -r -- "FAIL $1: $answer"
    exit 1
  fi
  print -r -- "PASS $1"
}

expect "bun is found where its installer puts it" "$work/home/.bun/bin/bun" 'whence -p bun' PATH=/usr/bin:/bin
expect "a Mac with a selected Xcode keeps it" none 'print -r -- "${DEVELOPER_DIR:-none}"' PATH=/usr/bin:/bin
expect "a Mac without a selected Xcode uses an installed one" "/*/usr/bin/actool" 'xcrun --find actool' PATH="$work/none:/usr/bin:/bin"
expect "the newest Xcode is taken" "$work/installed/Xcode-beta.app/Contents/Developer" "newest_xcode '$work/installed'" PATH=/usr/bin:/bin
expect "no Xcode is not an error" "" "newest_xcode '$work/home'" PATH=/usr/bin:/bin
expect "the caller's own choice comes first" "$work/own/bun /given" 'print -r -- "$(whence -p bun) $DEVELOPER_DIR"' \
  PATH="$work/own:$work/none:/usr/bin:/bin" DEVELOPER_DIR=/given
