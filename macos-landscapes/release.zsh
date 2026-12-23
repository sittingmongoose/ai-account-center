#!/bin/zsh
set -euo pipefail
mac=${0:A:h}
source "$mac/tools.zsh"
name=$(plutil -extract CFBundleName raw "$mac/Info.plist")
program=$(plutil -extract CFBundleExecutable raw "$mac/Info.plist")

stop() {
  print -u2 -r -- "$1"
  exit "${2:-1}"
}

step=release
if [[ ${1:-} == --install ]]; then
  step=install
  shift
fi
if (( $# < 1 || $# > 2 )) || [[ $1 == -* ]]; then
  stop "Build, sign and pack:   release.zsh <output directory> [packed scenery]
Put into Applications:  release.zsh --install <disk image> [applications directory]" 64
fi
given=${1:a}
extra=(${2:+"${2:a}"})

applications=/Applications
if [[ $step == install && -n $extra ]]; then applications=$extra; fi
target=$applications/$name.app
homes=("$target" "$HOME/Applications/$name.app")
installed=()
for home in $homes; do
  if [[ -d $home && -z $installed ]]; then installed=("$home"); fi
done

work=$(mktemp -d "${TMPDIR:-/tmp}/$program.XXXXXXXX")
work=${work:A}
image=$work/$name.dmg
volume=$work/volume
mounted=
leftovers=("$work")
typeset -A replaced
placed=
proven=
finish() {
  trap '' HUP INT TERM
  local home
  if [[ -n $proven ]]; then
    leftovers+=($replaced)
  else
    if [[ -e $placed ]]; then mv "$placed" "$slot/"; fi
    for home in ${(k)replaced}; do
      if [[ -e $replaced[$home] || -L $replaced[$home] ]]; then mv "$replaced[$home]" "$home"; fi
    done
    if [[ -n $placed ]]; then print -u2 -r -- "$name was not installed. What was there before is back." || true; fi
  fi
  if [[ -n $mounted ]]; then diskutil eject force "$volume" > /dev/null || true; fi
  rm -rf $leftovers
}
trap finish EXIT
trap 'exit 130' HUP INT TERM

checks=(Bundle)
if [[ $step == install ]]; then checks+=(Start); fi
for check in $checks; do
  xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -module-cache-path "$work/Modules" \
    "$mac/checks/bundle/$check.swift" -o "$work/$check"
done

if [[ $step == release ]]; then
  if [[ -e $given/$name.dmg ]]; then stop "$given/$name.dmg exists. Choose an empty output directory."; fi
  if [[ -z ${CODE_SIGN_IDENTITY:-} ]]; then
    identities=($(security find-identity -v -p codesigning | awk '$1 ~ /^[0-9]+\)$/ {print $2}'))
    if (( $#identities != 1 )); then
      stop "This Mac has $#identities signing identities. Set CODE_SIGN_IDENTITY to the one that signs $name."
    fi
    export CODE_SIGN_IDENTITY=$identities[1]
  fi
  bun "$mac/../KitSource/stage.mjs"
  zsh "$mac/build.zsh" "$work/build" $extra
  built=$work/build/$program.app
  "$work/Bundle" "$built" $installed
  diskutil image create blank --format ASIF --size 1g --volumeName "$name" --fs APFS "$work/disk.asif" > /dev/null
  diskutil image attach --nobrowse --mountPoint "$volume" "$work/disk.asif" > /dev/null
  mounted=1
  ditto "$built" "$volume/$name.app"
  ln -s /Applications "$volume/Applications"
  python3 -B "$mac/disk_window.py" "$volume/.DS_Store" "$name.app"
  cp "$built/Contents/Resources/AppIcon.icns" "$volume/.VolumeIcon.icns"
  has_custom_icon=$(printf '%016x04%046x' 0 0)
  xattr -wx com.apple.FinderInfo "$has_custom_icon" "$volume"
  diskutil eject force "$volume" > /dev/null
  mounted=
  diskutil image create from --format ULFO "$work/disk.asif" "$image" > /dev/null
else
  cp -c "$given" "$image"
fi

diskutil image attach --readOnly --nobrowse --mountPoint "$volume" "$image" > /dev/null
mounted=1
new=$volume/$name.app
if [[ ! -d $new || $(readlink "$volume/Applications") != /Applications ]]; then
  stop "The disk image does not hold $name and the Applications shortcut."
fi

if [[ $step == release ]]; then
  diff -r "$built" "$new"
  "$work/Bundle" "$new" $installed
  mkdir -p "$given"
  mv "$image" "$given/"
  print -r -- "$given/$name.dmg"
  exit
fi

"$work/Bundle" "$new" $installed
slot=$(mktemp -d "$applications/.$program.XXXXXXXX")
leftovers+=("$slot")
ditto "$new" "$slot/$name.app"
diff -r "$new" "$slot/$name.app"
if pgrep -x "$program" > /dev/null; then stop "$name is open. Quit it, then install."; fi
for home in $homes; do
  if [[ -e $home || -L $home ]]; then
    replaced[$home]=${home:h}/.$program.$$
    mv "$home" "$replaced[$home]"
  fi
done
placed=$target
mv "$slot/$name.app" "$target"
"$work/Bundle" "$target"
mkdir "$work/report"
"$work/Start" "$target" "$work/report" 60
proven=1
print -r -- "$target"
