import json
from pathlib import Path
import sys


def branch(source, enabled):
    result = []
    active = [True]
    for line in source.splitlines():
        directive = line.strip()
        if directive in ("#if MAC_TAKE_LAB", "#if !MAC_TAKE_LAB"):
            active.append(active[-1] and (enabled != ("!" in directive)))
        elif directive == "#else":
            active[-1] = active[-2] and not active[-1]
        elif directive == "#endif":
            active.pop()
        elif active[-1]:
            result.append(line)
    assert active == [True]
    return "\n".join(result)


mac = Path(sys.argv[1]) / "macos-landscapes"
hosts = "\n".join((mac / (name + ".swift")).read_text() for name in (
    "MacFaceTracker", "MacCameraFeed", "MacFrameProcessor", "MacTour", "MacMain", "MacBenchmark", "MacInteraction"))
build = (mac / "build.zsh").read_text()
lab = "\n".join(path.read_text() for path in sorted((mac / "lab").glob("*.swift")))
replay = branch(hosts, True) + "\n" + lab
live = branch(hosts, False)
checks = {
    "offline source supplied to production processor": "AVAssetReaderTrackOutput(" in lab and "processor.submit(" in lab,
    "one face processor for both sources": all(code.count("processor.submit(") == 1 and code.count("sequence.follow(") == 1 and code.count("VNDetectFaceLandmarksRequest(") == 1 for code in (live, replay)),
    "production receive and hand detector": all(code.count("self?.receive(frame)") == 1 and "trackHand(frame, angle: 0)" in code for code in (live, replay)) and "private func trackHand" in build and "private func finishHand" in build,
    "lab compile and launch opt-in": "MAC_TAKE_LAB" in build and "AAC_MAC_TAKE" in live and "MacTakeRun.configure" in replay,
    "live device and authorization preserved": live.count("AVCaptureDeviceInput(") == 1 and "AVCaptureDevice.authorizationStatus" in live and "MacTakeSource" not in live and "AVAssetReader" not in live,
    "no capture or camera authorization in take": all(word not in replay for word in ["AVCapture", "MacWebcam.device()", "MacCameraFeed()", "requestCamera()"]),
    "local silent single video only": all(word in lab for word in ["volumeIsLocal", "isRegularFile", "isUbiquitousItem", "forbidAll", ".audio", ".video", "isIdentity"]),
    "private take path": 'config.filter { $0.key.hasPrefix("LANDSCAPE_") }' in replay and "localizedDescription" not in lab and not any("log([" in line and "path" in line.lower() for line in lab.splitlines()),
    "no lab recording or network client": all(word not in lab for word in ["AVAssetWriter", "URLSession", "http://", "https://", "AVPlayer"]),
    "replay and live metrics distinct": '"macReplay"' in replay and 'info["trackingSource"] = "mac"' in live and '"macReplay"' not in live,
    "no synthetic feed or renderer-only success in take": "simulated = true" not in replay and "self.fpsCount > 0" not in replay and "self.fpsCount > 0" in live and "MacTakeMeasured(" in replay and "reader.status == .completed" in replay,
    "one-shot clock and asynchronous drains": "MacTakeAdvance(" in lab and "processor.drain" in lab and "await owner.tracker.drainHands()" in lab and "await handTask?.value" in replay,
    "native full load": all(token in lab for token in ['"LANDSCAPE_FIXED"] == nil', '"displayHz"] as? Int == 60', '"ratio"] as? Double == 1', '"LANDSCAPE_AUDIO_MIX": "full"', '"LANDSCAPE_ARMS": "both"']),
    "final report includes joint work": all(word in lab for word in ["sourceCadence", "pacedCadence", "processing95", "skipped", "poses", "inferences", "hands", "gestures", "audioFrames", "litFrames"]),
}
print(json.dumps({"checks": checks}, sort_keys=True))
sys.exit(0 if all(checks.values()) else 1)
