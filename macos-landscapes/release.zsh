#!/bin/zsh
set -euo pipefail
mac=${0:A:h}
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
source=${1:a}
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
volume=$work/volume
mounted=
leftovers=("$work")
typeset -A replaced
finish() {
  local home
  for home in ${(k)replaced}; do
    if [[ -e $replaced[$home] || -L $replaced[$home] ]]; then
      rm -rf "$home"
      mv "$replaced[$home]" "$home"
    fi
  done
  if [[ -n $mounted ]]; then hdiutil detach -quiet -force "$volume"; fi
  rm -rf $leftovers
}
trap finish EXIT
trap 'exit 130' HUP INT TERM

xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -module-cache-path "$work/Modules" \
  "$mac/checks/bundle/Bundle.swift" -o "$work/bundle"

open_image() {
  mkdir "$volume"
  hdiutil attach -quiet -readonly -nobrowse -mountpoint "$volume" "$1"
  mounted=1
  if [[ ! -d $volume/$name.app || $(readlink "$volume/Applications") != /Applications ]]; then
    stop "$1 does not hold $name and the Applications shortcut."
  fi
}

release() {
  local image=$source/$name.dmg disk=$work/disk identities
  if [[ -e $image ]]; then stop "$image exists. Choose an empty output directory."; fi
  if [[ -z ${CODE_SIGN_IDENTITY:-} ]]; then
    identities=($(security find-identity -v -p codesigning | awk '$1 ~ /^[0-9]+\)$/ {print $2}'))
    if (( $#identities != 1 )); then
      stop "This Mac has $#identities signing identities. Set CODE_SIGN_IDENTITY to the one that signs $name."
    fi
    export CODE_SIGN_IDENTITY=$identities[1]
  fi
  bun "$mac/../KitSource/stage.mjs"
  zsh "$mac/build.zsh" "$work/build" $extra
  mkdir "$disk"
  mv "$work/build/$program.app" "$disk/$name.app"
  ln -s /Applications "$disk/Applications"
  "$work/bundle" "$disk/$name.app" $installed
  hdiutil create -quiet -volname "$name" -srcfolder "$disk" -fs APFS -format ULFO "$work/$name.dmg"
  open_image "$work/$name.dmg"
  diff -r "$disk/$name.app" "$volume/$name.app"
  codesign --verify --deep --strict "$volume/$name.app"
  mkdir -p "$source"
  mv "$work/$name.dmg" "$image"
  print -r -- "$image"
}

install() {
  local home slot
  open_image "$source"
  "$work/bundle" "$volume/$name.app" $installed
  slot=$(mktemp -d "$applications/.$program.XXXXXXXX")
  leftovers+=("$slot")
  ditto "$volume/$name.app" "$slot/$name.app"
  diff -r "$volume/$name.app" "$slot/$name.app"
  if pgrep -x "$program" > /dev/null; then stop "$name is open. Quit it, then install."; fi
  for home in $homes; do
    if [[ -e $home || -L $home ]]; then
      replaced[$home]=${home:h}/.$program.$$
      mv "$home" "$replaced[$home]"
    fi
  done
  mv "$slot/$name.app" "$target"
  "$work/bundle" "$target"
  leftovers+=($replaced)
  replaced=()
  print -r -- "$target"
}

$step
