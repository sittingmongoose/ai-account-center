#!/bin/zsh
set -euo pipefail
work=$(mktemp -d "${TMPDIR:-/tmp}/AACLandscapes.start.XXXXXXXX")
work=${work:A}
finish() {
  pkill -KILL -f "$work/apps/" || true
  rm -rf "${work:?}"
}
trap finish EXIT
trap 'set +e; exit 130' HUP INT TERM

cat > "$work/main.swift" <<'SWIFT'
import AppKit

final class Guest: NSObject, NSApplicationDelegate {
    let manner: String

    init(_ manner: String) { self.manner = manner }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let folder = ProcessInfo.processInfo.environment["AAC_MAC_OUT"],
              let rows = FileHandle(forWritingAtPath: folder + "/metrics.jsonl") else { exit(2) }
        let parts = ["draws": ["{\"fps\":0}\n{\"fps\":", "59.8,\"gpu\":4}\n"],
                     "black": ["{\"fps\":0}\n"], "fails": ["{\"error\":\"Renderer failed\"}\n"]]
        for part in parts[manner] ?? [] { rows.write(Data(part.utf8)) }
        if manner == "waits" { FileHandle(forWritingAtPath: folder + "/open")?.write(Data("open\n".utf8)) }
    }
}

let manner = Bundle.main.object(forInfoDictionaryKey: "Manner") as? String ?? ""
if manner == "ends" { exit(0) }
if manner == "hangs" { pause() }
let guest = Guest(manner)
NSApplication.shared.delegate = guest
NSApp.run()
SWIFT
swift=(xcrun -sdk macosx swiftc -swift-version 6 -module-cache-path "$work/Modules")
"$swift[@]" "$work/main.swift" -o "$work/guest"
"$swift[@]" -parse-as-library "${0:A:h}/Start.swift" -o "$work/start"
for manner in draws ends fails black hangs closed waits; do
  contents=$work/apps/$manner.app/Contents
  mkdir -p "$contents/MacOS" "$work/$manner"
  cp -c "$work/guest" "$contents/MacOS/guest"
  plutil -create xml1 "$contents/Info.plist"
  for key value in CFBundleExecutable guest CFBundlePackageType APPL Manner "$manner" \
    CFBundleIdentifier "com.sittingmongoose.AACLandscapes.check.$manner"; do
    plutil -insert "$key" -string "$value" "$contents/Info.plist"
  done
  plutil -insert LSBackgroundOnly -bool true "$contents/Info.plist"
done
chmod a-x "$work/apps/closed.app/Contents/MacOS/guest"

running() { pgrep -f "$work/apps/[^ ]*/MacOS/guest" || true; }

judge() {
  if [[ $2 != $3 ]] || ! grep -qF -- "$4" "$work/log"; then
    print -u2 -r -- "FAIL $1: ended with $3"
    cat "$work/log" >&2
    exit 1
  fi
  if [[ $(running) != "${5:-}" ]]; then
    print -u2 -r -- "FAIL $1: the wrong apps are still running"
    exit 1
  fi
  print -r -- "PASS $1"
}

try() {
  local code=0
  "$work/start" "$work/apps/$2.app" "$work/$2" "$3" > "$work/log" || code=$?
  judge "$1" "$4" "$code" "$5"
}

try "an app that draws is accepted and closed" draws 20 0 "PASS start"
try "an app that ends at once is refused" ends 20 1 "ended before it drew"
try "an app that reports an error is refused" fails 20 1 "Renderer failed"
try "an app that shows no picture is refused" black 3 1 "drew nothing in 3 seconds"
try "an app that hangs at its start is refused" hangs 3 1 "drew nothing in 3 seconds"
try "an app that cannot be opened is refused" closed 20 1 "macOS does not open the app"

mkfifo "$work/waits/open"
exec {opened}<>"$work/waits/open"
"$work/start" "$work/apps/waits.app" "$work/waits" 20 > "$work/first" &
read -t 20 -u $opened
guest=$(running)
code=0
"$work/start" "$work/apps/waits.app" "$work/closed" 20 > "$work/log" || code=$?
judge "an app that was open before is left alone" 1 "$code" "already open" "$guest"
kill -TERM $!
code=0
wait $! || code=$?
mv "$work/first" "$work/log"
judge "an interrupted check closes the app" 1 "$code" "interrupted"
