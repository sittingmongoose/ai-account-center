#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
cat > "$work/RigidChecks.swift" <<'SWIFT'
@main
enum Checks {
    static func main() throws {
        webcam()
        lostFace()
        motion()
        try rigidMotion()
        let arguments = CommandLine.arguments
        if arguments.count > 1 {
            guard arguments.count == 3, let amplitude = Double(arguments[1]), let seed = UInt32(arguments[2]) else {
                preconditionFailure("Pass noise in half-resolution pixels followed by an unsigned seed")
            }
            try rigidMotion(noisePx: amplitude, seed: seed)
        }
    }
}
SWIFT
xcrun -sdk macosx swiftc -swift-version 6 -parse-as-library -O -wmo -num-threads 1 -j 1 \
    -module-cache-path "$work/Modules" -D LANDSCAPE_LAB \
    ios-app/AAC/Tracking.swift ios-app/AAC/Metal/DisplayPlan.swift \
    macos-landscapes/MacInput.swift macos-landscapes/MacMotion.swift \
    macos-landscapes/checks/Webcam.swift macos-landscapes/checks/LostFace.swift macos-landscapes/checks/Motion.swift \
    macos-landscapes/checks/RigidMotion.swift "$work/RigidChecks.swift" -o "$work/checks"
/usr/bin/time -l "$work/checks" "$@"
