@main
enum PolicyChecks {
    static func main() {
        precondition(MacTakePolicy([:]) == .native)
        precondition(MacTakePolicy(["LANDSCAPE_POLICY": "native"]) == .native)
        precondition(MacTakePolicy(["LANDSCAPE_POLICY": "auto"]) == nil)
        precondition(MacTakePolicy(["AAC_MAC_TAKE_POLICY": "auto"]) == .auto)
        precondition(MacTakePolicy(["AAC_MAC_TAKE_POLICY": "auto", "LANDSCAPE_POLICY": "auto"]) == .auto)
        precondition(MacTakePolicy(["AAC_MAC_TAKE_POLICY": "auto", "LANDSCAPE_POLICY": "native"]) == nil)
        precondition(MacTakePolicy(["AAC_MAC_TAKE_POLICY": "adaptiveTemporal"]) == nil)
        for policy in [MacTakePolicy.native, .auto] {
            let name = policy.rawValue
            precondition(MacTakePolicy(["AAC_MAC_TAKE_POLICY": name, "LANDSCAPE_FIXED": "1"]) == nil)
            func accepts(_ ratio: Double, hz: Int = 60, clock: Double = 0) -> Bool {
                policy.accepts(["displayHz": hz, "ratio": ratio, "clock": clock], resolved: name)
            }
            for percent in 0...110 {
                let valid = percent == 100 || (policy == .auto && percent >= 60 && percent < 100 && percent % 4 == 0)
                precondition(accepts(Double(percent) / 100) == valid)
            }
            precondition(!accepts(.nan) && !accepts(1, clock: .infinity) && !accepts(1, clock: -1))
            precondition(!accepts(1, hz: 30) && !accepts(1, hz: 120))
        }
        let raster = MacTakeRaster(policy: "auto", displayHz: 60, clock: 3.5,
                                   width: 1536, height: 998, outputWidth: 2560, outputHeight: 1664)
        precondition(raster.matches(.auto, hz: 60, ratio: 0.6))
        precondition(!raster.matches(.auto, hz: 30, ratio: 0.6))
        precondition(!raster.matches(.auto, hz: 60, ratio: 0.64))
        let full = MacTakeRaster(policy: "auto", displayHz: 60, clock: 3.5,
                                 width: 2560, height: 1664, outputWidth: 2560, outputHeight: 1664)
        precondition(full.matches(.auto, hz: 60, ratio: 1))
        precondition(!full.matches(.native, hz: 60, ratio: 1))
        print("PASS take policy, cadence, clock and render dimensions")
    }
}
