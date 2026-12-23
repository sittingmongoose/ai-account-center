import Foundation

@main
struct LandscapeK5Checks {
    static func main() {
        let cases = [nil, "0", "true", "1"] as [String?]
        var failures: [String] = []

        for value in cases {
            let environment = value.map { ["LANDSCAPE_PASS_FENCES": $0] } ?? [:]
            let launch = LandscapeK5(environment: environment)
            let expected = value == "1"
            if launch.passFences != expected || launch.capabilities([:])["passFences"] != expected ||
                launch.capabilities(["passFences": !expected])["passFences"] != !expected {
                failures.append("pass fences: unexpected gate or capability for " + String(describing: value))
            }
        }

        for failure in failures { print("FAIL LandscapeK5Checks " + failure) }
        if failures.isEmpty {
            print("PASS LandscapeK5Checks: \(cases.count) cases")
        } else {
            print("FAIL LandscapeK5Checks: \(failures.count) failures in \(cases.count) cases")
            exit(1)
        }
    }
}
