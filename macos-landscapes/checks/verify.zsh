bun "$mac/checks/credits.mjs" "$res"
"$swift[@]" -O -wmo -num-threads 1 -D LANDSCAPE_LAB -import-objc-header "$src/Metal/aac_kernel.h" \
  "$shared[@]" ios-app/Checks/Metal/DemoControllerDouble.swift "$mac/MacInput.swift" "$mac/MacMenu.swift" "$mac/MacAudience.swift" \
  "$mac/MacCameraFormat.swift" "$mac/MacMotion.swift" "$mac/MacFrameProcessor.swift" \
  "$mac/lab/MacTakeDurations.swift" "$mac"/checks/*.swift \
  "$work/aac_kernel.o" -lc++ -o "$work/checks"
/usr/bin/time -l "$work/checks" "$res"
mkdir "$work/feed"
"$swift[@]" -swift-version 5 -sanitize=thread -module-name AVFoundation -emit-module -emit-module-path "$work/feed/AVFoundation.swiftmodule" \
  -emit-library -static -o "$work/feed/libStandIn.a" "$mac/checks/feed/AVFoundation.swift"
"$swift[@]" -O -g -sanitize=thread -D LANDSCAPE_LAB -I "$work/feed" -L "$work/feed" -lStandIn \
  "$mac"/{MacCameraFeed,MacCameraFormat,MacFrameProcessor,MacInput,MacMotion}.swift "$src"/{Tracking,Metal/DisplayPlan}.swift \
  "$mac/checks/feed/Feed.swift" -o "$work/feed/check"
"$work/feed/check"
"$swift[@]" "$src/ReferenceLeanClock.swift" KitSource/Checks/LeanClockChecks.swift -o "$work/lean-clock"
/usr/bin/time -l "$work/lean-clock"
"$swift[@]" -D LANDSCAPE_LAB "$src/LabProcessCounters.swift" KitSource/Checks/CounterChecks.swift -o "$work/counters"
"$work/counters"
"$swift[@]" "$src/FoldSurveyGrid.swift" KitSource/Checks/SurveyChecks.swift -o "$work/survey"
"$work/survey"
{
  print 'import simd'
  awk '
    /^(enum StudioMenuAccessory|struct StudioMenuItem|struct StudioMenuSection) / { copying=1; if (last == "@MainActor") print last }
    copying { print; if ($0 == "}") copying=0 }
    { last=$0 }
  ' "$src/AccountCenterApp.swift"
  print 'extension DemoController {'
  awk '
    /^    (enum HeadTravel|func (setTravel|setGlassLook|toggleDepthLook|resetLegacy|legacy))/ { copying=1 }
    copying { print; if ($0 == "    }") copying=0 }
  ' "$src/AccountCenterApp.swift"
  print '}'
} > "$work/Legacy.swift"
"$swift[@]" "$work/Legacy.swift" "$src/LandscapeLooks.swift" "$src/Tracking.swift" KitSource/Checks/LegacyChecks.swift -o "$work/legacy"
"$work/legacy"
"$swift[@]" -O -wmo -num-threads 1 "$src"/Metal/{MetalFlights,DrawableHandover}.swift "$mac/MacPace.swift" "$mac/checks/pace/Trace.swift" -o "$work/pace"
/usr/bin/time -l "$work/pace" "$work/pace.jsonl"
python3 -B "$mac/checks/pace/test_pace.py"
if [[ ${AAC_MAC_TAKE_LAB:-0} == 1 ]]; then
  xcrun -sdk macosx clang -std=c11 -Wall -Wextra -Werror -O2 -I "$mac/lab" \
    "$mac/checks/take/clock_test.c" -o "$work/take-clock"
  "$work/take-clock"
  "$swift[@]" "$mac/lab/MacTakePolicy.swift" "$mac/checks/take/Policy.swift" -o "$work/take-policy"
  "$work/take-policy"
  python3 -B "$mac/checks/take/check_wiring.py" "$PWD"
  python3 -B "$mac/checks/take/test_metrics.py"
fi
