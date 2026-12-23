#!/bin/zsh
set -euo pipefail
if (( $# != 2 )); then
  print -u2 "Pass the disk image and an earlier signed app."
  exit 64
fi
mac=${0:A:h:h:h}
image=${1:a}
earlier=${2:A}
name=$(plutil -extract CFBundleName raw "$mac/Info.plist")
program=$(plutil -extract CFBundleExecutable raw "$mac/Info.plist")
work=$(mktemp -d "${TMPDIR:-/tmp}/$program.install.XXXXXXXX")
work=${work:A}
opened=
finish() {
  local volume
  if [[ -n $opened ]]; then kill "$opened"; fi
  for volume in "$work"/temporary/*/volume(N/); do diskutil eject force "$volume" > /dev/null || true; done
  chmod -R u+w "$work"
  rm -rf "${work:?}"
}
trap finish EXIT
trap 'exit 130' HUP INT TERM

fail() {
  print -u2 -r -- "FAIL $1"
  cat "$work/log" >&2
  exit 1
}

contents() {
  (cd "$1" && find . -path "./${2:-/}" -prune -o \( -type l -exec stat -f '%N -> %Y' {} + \) -o \( -type f -exec shasum -a 256 {} + \) | LC_ALL=C sort)
}

put() {
  HOME=$1 TMPDIR=$work/temporary zsh "$mac/release.zsh" --install "$image" "$1/System" > "$work/log" 2>&${errors:-1}
}

tidy() {
  [[ -z $(print -rl -- "$work/temporary"/*(DN)) ]] || fail "$1: temporary files are left"
}

accepted() {
  put "$work/$1" || fail "$2"
  [[ $(cd "$work/$1" && print -rl -- System/*(DN) Applications/*(DN)) == "System/$name.app" && ! -L "$work/$1/System/$name.app" ]] || fail "$2: another copy is left"
  [[ -z ${installed:-} || $(contents "$work/$1/System/$name.app") == $installed ]] || fail "$2: the app differs from the first install"
  tidy "$2"
  print -r -- "PASS $2"
}

refused() {
  local before=$(contents "$work/$1")
  if put "$work/$1"; then fail "$2: accepted"; fi
  grep -qF -- "$3" "$work/log" || fail "$2: refused for another reason"
  [[ $(contents "$work/$1" "${4:-}") == $before ]] || fail "$2: the installed app changed"
  tidy "$2"
  print -r -- "PASS $2"
}

mkdir "$work/temporary"
for home in empty link locked broken interrupted closed undeletable open foreign; do mkdir -p "$work/$home/System" "$work/$home/Applications"; done

accepted empty "a first install leaves one app"
installed=$(contents "$work/empty/System/$name.app")
refused empty "the same build is not installed twice" "does not follow build"

for home in link locked; do
  cp -cR "$earlier" "$work/$home/Applications/$name.app"
  ln -s "$work/$home/Applications/$name.app" "$work/$home/System/$name.app"
done
accepted link "the app replaces a link and the copy behind it"
chmod u-w "$work/locked/Applications"
refused locked "a swap that stops halfway is undone" "ermission denied"

mkdir "$work/unopenable"
cp -cR "$work/empty/System/$name.app" "$work/unopenable/"
ln -s /Applications "$work/unopenable/Applications"
chmod +a "everyone deny execute" "$work/unopenable/$name.app/Contents/MacOS/$program"
diskutil image create from --volumeName "$name" "$work/unopenable" "$work/unopenable.dmg" > "$work/log" 2>&1
for home in broken interrupted closed undeletable; do cp -cR "$earlier" "$work/$home/Applications/$name.app"; done
image=$work/unopenable.dmg refused broken "an app that does not start gives way to the one before it" "macOS does not open the app"

mkdir "$work/impatient"
print -rl -- '#!/bin/zsh -f' \
  'if [[ -e ${0:h}/placed ]]; then kill -INT $PPID; elif [[ $@[-1] == */System/*.app ]]; then : > "${0:h}/placed"; fi' \
  'exec "/bin/${0:t}" "$@"' > "$work/impatient/mv"
chmod +x "$work/impatient/mv"
ln "$work/impatient/mv" "$work/impatient/rm"
image=$work/unopenable.dmg PATH=$work/impatient:$PATH \
  refused interrupted "an undo that is interrupted at every step ends all the same" "macOS does not open the app"

exec {unwritable}< /dev/null
image=$work/unopenable.dmg errors=$unwritable refused closed "an undo in a closed terminal cleans up" "macOS does not open the app"

chmod a-w "$work/unopenable/$name.app/Contents/Resources"
diskutil image create from --volumeName "$name" "$work/unopenable" "$work/undeletable.dmg" > "$work/log" 2>&1
image=$work/undeletable.dmg refused undeletable "an app that cannot be deleted gives way too" "macOS does not open the app" "System/.$program.*"

cp -cR "$earlier" "$work/open/System/$name.app"
print -r -- 'import Darwin; pause()' > "$work/main.swift"
xcrun -sdk macosx swiftc -module-cache-path "$work/Modules" "$work/main.swift" -o "$work/$program"
"$work/$program" &
opened=$!
refused open "an open app is left alone" "is open"
kill "$opened"
opened=

cp -cR "$earlier" "$work/foreign/System/$name.app"
codesign --force --sign - --timestamp=none "$work/foreign/System/$name.app" 2> "$work/log"
refused foreign "an app from another signer is left alone" "macOS would ask for the camera again"
