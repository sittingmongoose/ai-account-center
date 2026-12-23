enum MacTakePolicy: String, Sendable {
    case native, auto

    init?(_ config: [String: String]) {
        guard let policy = Self(rawValue: config["AAC_MAC_TAKE_POLICY"] ?? "native"),
              config["LANDSCAPE_FIXED"] == nil,
              config["LANDSCAPE_POLICY"].map({ $0 == policy.rawValue }) ?? true else { return nil }
        self = policy
    }

    func accepts(_ info: [String: Any], resolved: String) -> Bool {
        guard resolved == rawValue, info["displayHz"] as? Int == 60,
              let clock = info["clock"] as? Double, clock.isFinite, clock >= 0 else { return false }
        switch self {
        case .native:
            return info["ratio"] as? Double == 1
        case .auto:
            guard let ratio = info["ratio"] as? Double else { return false }
            return stride(from: 60, through: 100, by: 4).contains { Double($0) / 100 == ratio }
        }
    }
}

struct MacTakeRaster: Encodable, Sendable {
    let policy: String
    let displayHz: Int
    let clock: Double
    let width, height, outputWidth, outputHeight: Int

    func matches(_ expected: MacTakePolicy, hz: Int, ratio: Double) -> Bool {
        guard hz == displayHz, expected.accepts(["displayHz": displayHz, "ratio": ratio, "clock": clock], resolved: policy),
              (1...8192).contains(outputWidth), (1...8192).contains(outputHeight) else { return false }
        return width == Int((Double(outputWidth) * ratio).rounded()) &&
               height == Int((Double(outputHeight) * ratio).rounded())
    }
}
