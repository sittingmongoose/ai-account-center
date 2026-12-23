import AVFoundation

extension Checks {
    static func builtInWebcam() {
        precondition(MacAction.key("i") == nil && MacAction.key("I") == nil)
        precondition(MacAction.key("i", repeating: true) == nil)
        precondition(MacAction.key("f") == .camera)
        precondition(MacAction.key("g") == .hands && MacAction.key("c") == .center)
        precondition(MacWebcam.accepts(.builtInWideAngleCamera, connected: true, suspended: false, continuity: false))
        precondition(!MacWebcam.accepts(.builtInWideAngleCamera, connected: false, suspended: false, continuity: false))
        precondition(!MacWebcam.accepts(.builtInWideAngleCamera, connected: true, suspended: true, continuity: false))
        precondition(!MacWebcam.accepts(.builtInWideAngleCamera, connected: true, suspended: false, continuity: true))
        for type: AVCaptureDevice.DeviceType in [.external, .continuityCamera, .deskViewCamera] {
            precondition(!MacWebcam.accepts(type, connected: true, suspended: false, continuity: false))
        }

        for rate in [30, 60] {
            var cadence = CaptureCadence()
            cadence.receive(40)
            cadence.receive(40)
            cadence.receive(.infinity)
            cadence.receive(39)
            for i in 1...120 { cadence.receive(40 + Double(i) / Double(rate)) }
            let measured = cadence.take()
            precondition(measured["intervals"] == 120 && abs(measured["hz"]! - Double(rate)) < 0.000001)
            for key in ["medianMs", "p95Ms", "maxMs"] {
                precondition(abs(measured[key]! - 1000 / Double(rate)) < 0.000001)
            }
            precondition(cadence.take().isEmpty)
        }
        print("PASS built-in webcam only, head and hand keys, capture cadence and latency")
    }
}
