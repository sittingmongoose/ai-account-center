#!/bin/zsh
set -euo pipefail
mac=${0:A:h:h}
app=${1:?Pass the built AACLandscapes.app path}
res=${app:A}/Contents/Resources
cd "$mac/.."
src=${AAC_PHONE_SOURCE:-$PWD/PhoneKit/AAC}
work=$(mktemp -d "${TMPDIR:-/tmp}/landscapes-check.XXXXXXXX")
trap 'rm -rf "${work:?}"' EXIT
export CLANG_MODULE_CACHE_PATH="$work/Modules"
export TMPDIR="$work/"
target=arm64-apple-macosx$(plutil -extract LSMinimumSystemVersion raw "$mac/Info.plist")
xcrun -sdk macosx clang++ -std=c++17 -O3 -ffp-contract=off -fno-fast-math -target "$target" -c "$src/Metal/aac_kernel.cpp" -o "$work/aac_kernel.o"
shared=("$src"/Metal/*.swift "$src"/LandscapeK5.swift(N) "$src"/Tracking.swift "$src/LandscapeLooks.swift")
shared=(${shared:#*/MetalGradeDisplay.swift})
swift=(xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -j 1 -target "$target" -module-cache-path "$work/Modules")
source "$mac/checks/verify.zsh"
