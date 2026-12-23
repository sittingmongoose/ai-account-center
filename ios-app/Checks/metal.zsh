#!/bin/zsh
set -euo pipefail
packed=
if [[ -d ${1:-} ]]; then
  packed=${1:A}
  shift
fi
cd "${0:A:h}/../.."
source macos-landscapes/tools.zsh
src=$PWD/ios-app/AAC
checks=$PWD/ios-app/Checks/Metal
programs=("$checks"/*Checks.swift)
programs=(${${programs:t}%Checks.swift})
if (( $# )); then
  wanted=("$@")
  unknown=(${wanted:|programs})
  if (( $#unknown )); then
    print -u2 "There is no check named $unknown. Choose from $programs."
    exit 1
  fi
  programs=($wanted)
fi
work=$(mktemp -d "${TMPDIR:-/tmp}/metal-checks.XXXXXXXX")
trap 'rm -rf "${work:?}"' EXIT
res=$work/resources
derived=${packed:-$work}/derived
mkdir "$res" "$work/pictures"
export CLANG_MODULE_CACHE_PATH="$work/Modules"
export NSUnbufferedIO=YES
target=arm64-apple-macosx$(plutil -extract LSMinimumSystemVersion raw macos-landscapes/Info.plist)
swift=(xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -O -target "$target" -module-cache-path "$work/Modules"
  -import-objc-header "$src/Metal/aac_kernel.h")
typeset -F SECONDS
failed=()

prepare_scenery() {
  if [[ -n $packed ]]; then
    cp -R "$packed/resources/." "$res/"
  else
    bun scripts/hologram/metal/pack.mjs "$derived" "$res"
  fi
  bun "$checks/Samples.mjs" "$res/samples.json" "$res/tour.json"
  local shader job jobs=()
  for shader in "$src"/Metal/{MetalFinish,TemporalGlass}.metal "$derived/Landscapes.metal"; do
    xcrun -sdk macosx metal -mmacosx-version-min="${target#*macosx}" -c "$shader" -o "$work/${shader:t:r}.air" &
    jobs+=($!)
  done
  for job in $jobs; do wait $job; done
  xcrun -sdk macosx metallib "$work"/*.air -o "$res/default.metallib"
}

build_engine() {
  local engine=("$src"/Metal/*.swift "$src"/LandscapeK5.swift(N) "$src/Tracking.swift")
  xcrun -sdk macosx clang++ -std=c++17 -O3 -ffp-contract=off -fno-fast-math -target "$target" \
    -c "$src/Metal/aac_kernel.cpp" -o "$work/aac_kernel.o"
  "$swift[@]" -enable-testing -module-name LandscapeEngine -emit-module -emit-module-path "$work/LandscapeEngine.swiftmodule" \
    -emit-library -static -o "$work/libLandscapeEngine.a" ${engine:#*/MetalGradeDisplay.swift}
}

build() {
  local witness=()
  if [[ $1 == Scenes ]]; then witness=("$checks/FoldedWitness.swift"); fi
  "$swift[@]" -module-name "${1}Checks" -Xfrontend -testable-import-module -Xfrontend LandscapeEngine \
    -I "$work" -L "$work" -lLandscapeEngine "$work/aac_kernel.o" -lc++ "$checks/${1}Checks.swift" $witness -o "$work/$1"
}

report() {
  local label=$1 began=$SECONDS verdict=passed
  shift
  if ! "$@" > "$work/report" 2>&1; then
    verdict=FAILED
    failed+=("$label")
    tail -n 40 "$work/report"
  fi
  printf '%6.1f s  %s %s\n' $(( SECONDS - began )) $verdict "$label"
}

catalog() { gunzip -c ios-app/Renderer/Landscapes.gz | "$work/Pipeline" --catalog; }
sampled() { bun "$checks/${1}Samples.mjs" | "$work/$1"; }

check() {
  local mode program=$work/$1
  case $1 in
    Binding) report $1 "$program" "$res" ;;
    Finish|Temporal) report $1 "$program" "$res/default.metallib" ;;
    Flock|Glacier|Shadow) report $1 sampled $1 ;;
    Pipeline)
      report $1 "$program"
      report "$1, every style" catalog
      ;;
    Refresh)
      for mode in OVERLAP REFINEMENT PAGES ENTRANCES REFRESHES; do
        report "$1, ${(L)mode}" env $mode=1 "$program" "$res"
      done
      report "$1, parity" env PARITY=1 REPEATS=1 BETWEEN=2 "$program" "$res"
      ;;
    Scenes)
      report $1 "$program" "$res" "$work/pictures"
      report "$1, resizing" env FOLD=1 RESIZE=1 NO_SHOTS=1 COUNT=41 W=626 H=890 "$program" "$res" "$work/pictures"
      report "$1, from the viewer's place" env EYE=1152 "$program" "$res" "$work/pictures" skyline ring
      report "$1, road reflections" env ROAD_REFLECTIONS=1 WEEK=1 EYE=1152 W=1878 H=2670 COUNT=121 TIME=28 OPENING=126.02 \
        EYE_HEIGHT=247 EYE_DISTANCE=182 TABLETOP=1 HALF_BEND=3.1 "$program" "$res" "$work/pictures" skyline
      ;;
    *) report $1 "$program" ;;
  esac
}

prepare_scenery &
scenery=$!
build_engine
wait $scenery
printf '%6.1f s  engine and scenery built\n' $SECONDS

mkfifo "$work/built"
exec {built}<> "$work/built"
for lane in {1..4}; do
  (
    for (( n = lane; n <= $#programs; n += 4 )); do
      if build $programs[n] > "$work/$programs[n].log" 2>&1; then
        print -u $built "$programs[n] built"
      else
        print -u $built "$programs[n] broken"
      fi
    done
  ) &
done
for (( n = 1; n <= $#programs; n++ )); do
  read -r -u $built program state
  if [[ $state == built ]]; then
    check $program
  else
    report "$program, build" eval 'cat "$work/$program.log"; false'
  fi
done
if (( $#failed )); then
  print -u2 "$#failed of the Metal checks failed: ${(j:; :)failed}"
  exit 1
fi
printf '%6.1f s  All Metal checks passed.\n' $SECONDS
