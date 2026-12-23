#!/bin/zsh
set -euo pipefail
cd "${0:A:h}/../.."
source macos-landscapes/tools.zsh
src=$PWD/ios-app/AAC
checks=$PWD/ios-app/Checks
work=$(mktemp -d "${TMPDIR:-/tmp}/aac-app-checks.XXXXXXXX")
data=${work:t}
trap 'rm -rf "${work:?}" "$HOME"/Library/{WebKit,Caches,HTTPStorages}/"${data:?}"*(N)' EXIT
target=arm64-apple-macosx$(plutil -extract LSMinimumSystemVersion raw macos-landscapes/Info.plist)

build() {
  xcrun -sdk macosx swiftc -swift-version 6 -target "$target" -module-cache-path "$work/Modules" -o "$work/$1" "${@:2}"
}

builds=()
build rules "$src"/{DashboardOrigin,Tracking,HandGestures,HandVision,PageControl}.swift "$checks/main.swift" &
builds+=($!)
build "$data" -parse-as-library "$src"/{DashboardOrigin,DashboardData}.swift "$checks/Data/DataChecks.swift" &
builds+=($!)
for program in $builds; do wait $program; done

"$work/rules"
for step in sign-in restart after; do "$work/$data" $step; done
print "All checks of the iPhone app's rules and web data passed."
