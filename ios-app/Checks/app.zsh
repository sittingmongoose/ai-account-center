#!/bin/zsh
set -euo pipefail
cd "${0:A:h}/../.."
source macos-landscapes/tools.zsh
src=$PWD/ios-app/AAC
checks=$PWD/ios-app/Checks
work=$(mktemp -d "${TMPDIR:-/tmp}/aac-app-checks.XXXXXXXX")
data=${work:t}
trap 'rm -rf "${work:?}" "$HOME"/Library/{WebKit,Caches,HTTPStorages}/"${data:?}"*(N)' EXIT
mac=arm64-apple-macosx$(plutil -extract LSMinimumSystemVersion raw macos-landscapes/Info.plist)
phone=arm64-apple-ios$(sed -n 's/.*IPHONEOS_DEPLOYMENT_TARGET = \(.*\);/\1/p' ios-app/AAC.xcodeproj/project.pbxproj | sort -u)-macabi
phonekit=$(xcrun --sdk macosx --show-sdk-path)/System/iOSSupport

build() {
  xcrun -sdk macosx swiftc -swift-version 6 -module-cache-path "$work/Modules" -o "$work/$1" -target "$2" "${@:3}"
}

build_view() {
  xcrun -sdk macosx clang++ -std=c++17 -target "$phone" -c "$src/Metal/aac_kernel.cpp" -o "$work/aac_kernel.o"
  build "$data-view" "$phone" -parse-as-library -Fsystem "$phonekit/System/Library/Frameworks" \
    -I "$phonekit/usr/lib/swift" -L "$phonekit/usr/lib/swift" -import-objc-header "$src/Metal/aac_kernel.h" \
    "$src"/{DashboardOrigin,DisplayView,HologramDisplay,Tracking}.swift "$src"/Metal/*.swift "$work/aac_kernel.o" -lc++ \
    "$checks/Cover/CoverChecks.swift"
}

builds=()
build rules "$mac" "$src"/{DashboardOrigin,Tracking,HandGestures,HandVision,PageControl,PageRecovery}.swift "$checks/main.swift" &
builds+=($!)
build "$data" "$mac" -parse-as-library "$src"/{DashboardOrigin,DashboardData}.swift "$checks/Data/DataChecks.swift" &
builds+=($!)
build_view &
builds+=($!)
for program in $builds; do wait $program; done

"$work/rules"
"$work/$data-view"
for step in sign-in restart after; do "$work/$data" $step; done
print "All checks of the iPhone app's rules, web data and scene view passed."
