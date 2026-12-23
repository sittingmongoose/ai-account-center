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
  local disk
  if [[ -n $opened ]]; then kill "$opened"; fi
  pkill -f "$work/attaching/" || true
  for disk in $(hdiutil info | awk -v here="$work/" '/^image-path/ {ours = index($0, here)} ours && /^\/dev\/disk/ {print $1; ours = 0}'); do
    diskutil eject force "$disk" > /dev/null || true
  done
  chmod -R u+w "$work"
  rm -rf "${work:?}"
}
trap finish EXIT
trap 'set +e; exit 130' HUP INT TERM

fail() {
  print -u2 -r -- "FAIL $1"
  cat "$work/log" >&2
  exit 1
}

contents() {
  (cd "$1" && find . -path "./${2:-/}" -prune -o -type d -print -o \( -type l -exec stat -f '%N -> %Y' {} + \) -o \( -type f -exec shasum -a 256 {} + \) | LC_ALL=C sort)
}

put() {
  HOME=$1 TMPDIR=$work/temporary perl -e 'setpgrp; $ENV{INSTALL} = $$; exec @ARGV' zsh "$mac/release.zsh" --install "$image" "$1/System" > "$work/log" 2>&${errors:-1}
}

tidy() {
  [[ -z $(print -rl -- "$work/temporary"/*(DN)) ]] || fail "$1: temporary files are left"
  [[ $(hdiutil info) != *"$work/temporary/"* ]] || fail "$1: a disk image is still attached"
}

interrupted() {
  local before=$(contents "$work/$1") code=0
  put "$work/$1" || code=$?
  if (( ! code )); then return 1; fi
  (( code == 130 )) || fail "$2: ended with $code"
  [[ $(contents "$work/$1") == $before ]] || fail "$2: what was there before changed"
  tidy "$2"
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
for home in empty distant link locked stopped jammed broken interrupted closed undeletable open foreign; do mkdir -p "$work/$home/System" "$work/$home/Applications"; done

accepted empty "a first install leaves one app"
installed=$(contents "$work/empty/System/$name.app")
refused empty "the same build is not installed twice" "does not follow build"

mkdir "$work/shelf" "$work/elsewhere"
cp -c "$image" "$work/shelf/"
diskutil image create from --volumeName "$name" "$work/shelf" "$work/shelf.dmg" > "$work/log" 2>&1
diskutil image attach --readOnly --nobrowse --mountPoint "$work/elsewhere" "$work/shelf.dmg" > "$work/log" 2>&1
image=$work/elsewhere/${image:t} accepted distant "a disk image on another volume installs too"

for home in link locked stopped; do
  cp -cR "$earlier" "$work/$home/Applications/$name.app"
  ln -s "$work/$home/Applications/$name.app" "$work/$home/System/$name.app"
done
accepted link "the app replaces a link and the copy behind it"
chmod u-w "$work/locked/Applications"
refused locked "a swap that stops halfway is undone" "ermission denied"

mkdir "$work/attaching" "$work/steps" "$work/steps/compiled"
cat > "$work/attaching/main.swift" <<'SWIFT'
import DiskArbitration
import Foundation

let install = pid_t(ProcessInfo.processInfo.environment["INSTALL"]!)!
let session = DASessionCreate(nil)!
let volume = [kDADiskDescriptionVolumeNameKey: CommandLine.arguments[1]] as CFDictionary
DARegisterDiskAppearedCallback(session, volume, { _, _ in
    kill(-install, SIGINT)
    exit(0)
}, nil)
DASessionSetDispatchQueue(session, .main)
dispatchMain()
SWIFT
xcrun -sdk macosx swiftc -module-cache-path "$work/Modules" "$work/attaching/main.swift" -o "$work/attaching/interrupt"
cat > "$work/attaching/diskutil" <<'TOOL'
#!/bin/zsh -f
path=($path[2,-1])
if [[ "$1 $2" == "image attach" ]]; then
  "${0:h}/interrupt" "${${0:h:h}:t}" &
fi
exec diskutil "$@"
TOOL
diskutil image create from --volumeName "${work:t}" "$work/attaching" "$work/awaited.dmg" > "$work/log" 2>&1
cat > "$work/steps/diskutil" <<'TOOL'
#!/bin/zsh -f
path=($path[2,-1])
print -r -- "${0:t} $@" >> "$STEPS"
"${0:t}" "$@"
result=$?
if (( $(wc -l < "$STEPS") == STOP )); then kill -INT -- -$INSTALL; fi
exit $result
TOOL
cat > "$work/steps/xcrun" <<'TOOL'
#!/bin/zsh -f
path=($path[2,-1])
ready=${0:h}/compiled/${@[-1]:t}
if [[ $1 == --find ]]; then exec xcrun "$@"; fi
if [[ ! -e $ready ]]; then xcrun "${(@)@[1,-2]}" "$ready"; fi
cp "$ready" "$@[-1]"
TOOL
chmod +x "$work/attaching/diskutil" "$work/steps"/*(.)
for tool in cp ditto mkdir mktemp mv rm; do ln "$work/steps/diskutil" "$work/steps/$tool"; done

image=$work/awaited.dmg PATH=$work/attaching:$PATH interrupted stopped "stopped while the disk image is attached" ||
  fail "nothing stopped the install while the disk image was attached"
print -r -- "PASS an install that is stopped while the disk image is attached leaves nothing behind"
export STEPS=$work/taken STOP=1
while
  : > "$STEPS"
  PATH=$work/steps:$PATH interrupted stopped "stopped after step $STOP"
do (( STOP++ )); done
[[ $(sed -n ${STOP}p "$STEPS") == (diskutil|rm)* ]] || fail "nothing stopped the install after $(sed -n ${STOP}p "$STEPS")"
[[ $(contents "$work/stopped/System/$name.app") == $installed ]] || fail "the last install differs from the first"
print -r -- "PASS an install that is stopped after any of its $(( STOP - 1 )) steps leaves nothing behind"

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

mkdir "$work/jamming"
print -rl -- '#!/bin/zsh -f' 'if [[ $@[-1] == */ ]]; then exit 1; fi' '/bin/mv "$@"' \
  'if [[ $@[-1] == */System/*.app ]]; then kill -INT -- -$INSTALL; fi' > "$work/jamming/mv"
chmod +x "$work/jamming/mv"
cp -cR "$earlier" "$work/jammed/System/$name.app"
if PATH=$work/jamming:$PATH put "$work/jammed"; then fail "nothing stopped the install after the swap"; fi
[[ $(contents "$work/jammed/System"/.$program.<->) == $(contents "$earlier") ]] || fail "an undo that cannot move the new app away: the app before it changed"
print -r -- "PASS an undo that cannot move the new app away keeps the one before it"
