#!/bin/zsh
set -euo pipefail
mac=${0:A:h}
source "$mac/tools.zsh"
cd "$mac/.."
src=${AAC_PHONE_SOURCE:-$PWD/PhoneKit/AAC}
src=${src:A}
if [[ -z ${AAC_PHONE_SOURCE:-} ]]; then
  for owner in ios-app/AAC/**/*.(swift|metal|cpp|h)(N) KitSource/*.swift(N); do
    [[ $owner == ios-app/AAC/AccountCenterApp.swift ]] && continue
    cmp -s "$owner" "$src/${${owner#ios-app/AAC/}#KitSource/}" && continue
    print -u2 "PhoneKit does not match $owner. Run bun KitSource/stage.mjs first."
    exit 1
  done
fi
out=${1:-$PWD/target/macos-landscapes}
mkdir -p "$out"
out=${out:A}
if [[ -e "$out/AACLandscapes.app" ]]; then
  print -u2 "Output bundle exists. Choose an empty output directory."
  exit 1
fi
work=$(mktemp -d "$out/build.XXXXXXXX")
trap 'rm -rf "${work:?}"' EXIT
app=$work/AACLandscapes.app
contents=$app/Contents
res=$contents/Resources
mkdir -p "$contents/MacOS" "$res" "$work/shim"
cp "$mac/Info.plist" "$contents/"
plutil -lint "$contents/Info.plist"
deployment=$(plutil -extract LSMinimumSystemVersion raw "$contents/Info.plist")
target=arm64-apple-macosx$deployment
export CLANG_MODULE_CACHE_PATH="$work/Modules"
export SWIFT_MODULECACHE_PATH="$work/Modules"
export TMPDIR="$work/"
clock=($(date -u "+%Y %m%d %H%M%S"))
plutil -insert CFBundleVersion -string "$clock[1].$((10#$clock[2])).$((10#$clock[3]))" "$contents/Info.plist"
xcrun actool "$mac/AppIcon.icon" --compile "$res" --app-icon AppIcon --include-all-app-icons \
  --output-partial-info-plist "$work/icon.plist" --platform macosx --target-device mac --minimum-deployment-target "$deployment" \
  --development-region en --enable-on-demand-resources NO --output-format human-readable-text --errors --warnings --notices
/usr/libexec/PlistBuddy -c "Merge '$work/icon.plist'" "$contents/Info.plist"
if (( $# > 1 )); then
  cp "$2/derived/Landscapes.metal" "$work/"
  cp -R "$2/resources/." "$res/"
else
  bun scripts/hologram/metal/pack.mjs "$work" "$res"
fi
cp "$src"/{tour.json,DuoSound.jsbundle,Studio.html,*.mp3} LICENSE "$res/"
notices=web-dashboard/public/assets/THIRD-PARTY-NOTICES.txt
part="Part 1: The landscapes"
if ! awk -v part="$part" '/^Part [0-9]+: / { copying = $0 == part; found += copying; next } copying; END { exit found != 1 }' \
  "$notices" > "$res/THIRD-PARTY-NOTICES.txt"; then
  print -u2 "$notices needs exactly one heading \"$part\". The app shows the credits below it."
  exit 1
fi
for shader in "$src"/Metal/{MetalFinish,TemporalGlass}.metal "$work/Landscapes.metal"; do
  xcrun -sdk macosx metal -mmacosx-version-min="$deployment" -c "$shader" -o "$work/${shader:t:r}.air"
done
xcrun -sdk macosx metallib "$work"/*.air -o "$res/default.metallib"
for unit in "$src/Metal/aac_kernel.cpp" "$src/DuoMixer.cpp"; do
  xcrun -sdk macosx clang++ -std=c++17 -O3 -ffp-contract=off -fno-fast-math -target "$target" -c "$unit" -o "$work/${unit:t:r}.o"
done
{
  print -l 'import CryptoKit' 'import Foundation' 'import Metal' 'import QuartzCore' 'import WebKit'
  for declaration in 'final class RecordShelf' 'final class StudioHandler' 'struct CapacityTrial'; do
    awk -v name="$declaration" '
      index($0, name) == 1 && substr($0,length(name)+1,1) ~ /[ :]/ {
        count++
        copying=1
        if (last == "@MainActor") print last
      }
      copying { print; if ($0 == "}") copying=0 }
      {last=$0}
      END {if (copying || count != 1) exit 1}
    ' "$src/AccountCenterApp.swift"
  done
} > "$work/Shared.swift"
{
  cat "$mac/MacFaceTracker.swift"
  print 'extension MacFaceTracker {'
  awk '
    /^    private func trackHand\(/ { count++; copying=1 }
    /^    private func finishHand\(/ { count++; copying=1 }
    copying { sub(/_ frame: ARFrame,/, "_ frame: MacCameraFrame,"); print; if ($0 == "    }") copying=0 }
    END {if (copying || count != 2) exit 1}
  ' "$src/FaceTracker.swift"
  print '}'
} > "$work/MacFaceTracker.swift"
hosts=("$mac"/*.swift)
hosts=(${hosts:#*/MacFaceTracker.swift} "$work/MacFaceTracker.swift")
swift=(xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -j 1 -target "$target" -module-cache-path "$work/Modules")
"$swift[@]" -O -module-name UIKit -emit-module -emit-module-path "$work/shim/UIKit.swiftmodule" \
  -emit-library -static -o "$work/shim/libUIKit.a" "$mac/shim/UIKit.swift"
shared=("$src"/Metal/*.swift "$src"/LandscapeK5.swift(N) "$src/Tracking.swift" "$src/LandscapeLooks.swift")
platform=("$src"/{HandGestures,HandVision,NativeSound,StudioAudio,ReferenceLeanClock}.swift)
shared=(${shared:#*/MetalGradeDisplay.swift})
bridge="$src/DuoMixer.h"
if [[ ${AAC_MAC_TAKE_LAB:-0} == 1 ]]; then
  bridge="$work/Take.h"
  print -l '#include "DuoMixer.h"' '#include "MacTakeClock.h"' > "$bridge"
  hosts+=(-D MAC_TAKE_LAB -I "$src" -I "$mac/lab" "$mac/lab"/*.swift)
fi
/usr/bin/time -l "$swift[@]" -O -wmo -num-threads 1 -module-name AACLandscapes -D DUO_AUDIO_TRIAL -D LANDSCAPE_LAB \
  "$shared[@]" "$platform[@]" "$work/Shared.swift" "$hosts[@]" -import-objc-header "$bridge" \
  -I "$work/shim" -L "$work/shim" -lUIKit "$work"/*.o -lc++ -o "$contents/MacOS/AACLandscapes"
source "$mac/checks/verify.zsh"
chmod -R u=rwX,go=rX "$app"
identity=${CODE_SIGN_IDENTITY:--}
sign=(codesign --force --sign "$identity" --timestamp=none "$app")
if [[ $identity == - ]]; then
  "$sign[@]"
else
  signer=com.sittingmongoose.AACLandscapes.sign.$$
  mkfifo "$work/signed"
  plutil -create xml1 "$work/sign.plist"
  plutil -insert Label -string "$signer" "$work/sign.plist"
  plutil -insert RunAtLoad -bool true "$work/sign.plist"
  plutil -insert ProgramArguments -array "$work/sign.plist"
  for word in /bin/zsh -c '"${@:2}" 2> "$1.log"; print $? > "$1"' sign "$work/signed" "$sign[@]"; do
    plutil -insert ProgramArguments -string "$word" -append "$work/sign.plist"
  done
  exec {answer}<>"$work/signed"
  launchctl bootstrap "gui/$UID" "$work/sign.plist"
  signed=
  read -t 120 -u $answer signed || true
  launchctl bootout "gui/$UID/$signer"
  if [[ $signed != 0 ]]; then
    print -u2 "The signed-in Mac session did not sign the app. Its screen may show a keychain question."
    cat "$work/signed.log" >&2
    exit 1
  fi
fi
codesign --verify --deep --strict "$app"
mv "$app" "$out/"
print -r -- "$out/AACLandscapes.app"
