import Foundation

struct LandscapeK5: Sendable {
    static let launch = LandscapeK5(environment: ProcessInfo.processInfo.environment)

    let passFences: Bool

    init(environment: [String: String]) {
        passFences = environment["LANDSCAPE_PASS_FENCES"] == "1"
    }

    func capabilities(_ built: [String: Bool]) -> [String: Bool] {
        var features = built
        if features["passFences"] == nil { features["passFences"] = passFences }
        return features
    }
}
