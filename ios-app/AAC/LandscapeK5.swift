import Foundation

struct LandscapeK5: Sendable {
    static let names: [String] = ["PCMREUSE", "WEBCACHE", "VISIONCTX", "COVEBED", "COVESEA", "STORMCOLUMNS", "HANDREGION"]
    static let launch = LandscapeK5(environment: ProcessInfo.processInfo.environment)

    let values: [String: Bool]
    let passFences: Bool

    init(environment: [String: String]) {
        passFences = environment["LANDSCAPE_PASS_FENCES"] == "1"
        values = Dictionary(uniqueKeysWithValues: Self.names.map { name in
            (name, environment["LANDSCAPE_K5_" + name] == "1")
        })
    }

    func enabled(_ name: String) -> Bool {
        values[name] == true
    }

    func capabilities(_ built: [String: Bool]) -> [String: Bool] {
        var features = built
        if features["passFences"] == nil { features["passFences"] = passFences }
        for (name, enabled) in values {
            let key = "k5." + name
            if features[key] == nil { features[key] = enabled }
        }
        return features
    }
}
