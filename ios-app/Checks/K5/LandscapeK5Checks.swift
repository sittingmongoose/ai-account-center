import Foundation

@main
struct LandscapeK5Checks {
    static func main() {
        var cases = 0
        var failures: [String] = []

        func expect(_ label: String, _ environment: [String: String], on: Set<String>) {
            cases += 1
            let k5 = LandscapeK5(environment: environment)
            let published = k5.capabilities([:])
            for name in LandscapeK5.names {
                let wanted = on.contains(name)
                if k5.enabled(name) != wanted || k5.values[name] != wanted || published["k5." + name] != wanted {
                    failures.append("\(label): \(name) enabled=\(k5.enabled(name)) value=\(String(describing: k5.values[name])) capability=\(String(describing: published["k5." + name])) wanted=\(wanted)")
                }
            }
            if k5.enabled("BLOOMZERO") || k5.enabled("") {
                failures.append("\(label): an unknown name is on")
            }
        }

        for value in [nil, "0", "true", "1"] as [String?] {
            let environment = value.map { ["LANDSCAPE_PASS_FENCES": $0] } ?? [:]
            let launch = LandscapeK5(environment: environment)
            let expected = value == "1"
            cases += 1
            if launch.passFences != expected || launch.capabilities([:])["passFences"] != expected ||
                launch.capabilities(["passFences": !expected])["passFences"] != !expected {
                failures.append("pass fences: unexpected gate or capability for " + String(describing: value))
            }
            expect("pass fences independent", environment, on: [])
        }
        let names = LandscapeK5.names
        expect("unset", [:], on: [])
        for value in [nil, "0", "1", "true", "01", " 1"] as [String?] {
            let environment = value.map { ["LANDSCAPE_K5_HANDREGION": $0] } ?? [:]
            let selected = LandscapeK5(environment: environment)
            let expected = value == "1"
            cases += 1
            if selected.enabled("HANDREGION") != expected ||
                selected.capabilities([:])["k5.HANDREGION"] != expected {
                failures.append("Unexpected active hand crop for " + String(describing: value))
            }
        }
        expect("unrelated variables only", ["LANDSCAPE_K5": "1", "LANDSCAPE_K5_BLOOMZERO": "1", "K5_COVESEA": "1"], on: [])
        for name in names {
            expect("\(name)=1 alone", ["LANDSCAPE_K5_" + name: "1"], on: [name])
            expect("\(name)=0 alone", ["LANDSCAPE_K5_" + name: "0"], on: [])
            var rest = Dictionary(uniqueKeysWithValues: names.map { ("LANDSCAPE_K5_" + $0, "1") })
            rest["LANDSCAPE_K5_" + name] = "0"
            expect("\(name)=0 with the others 1", rest, on: Set(names).subtracting([name]))
        }
        for value in ["true", "yes", "on", "2", "01", " 1", "1 ", "", "ON", "TRUE"] {
            let environment = Dictionary(uniqueKeysWithValues: names.map { ("LANDSCAPE_K5_" + $0, value) })
            expect("all \(String(reflecting: value))", environment, on: [])
        }
        let built = LandscapeK5(environment: ["LANDSCAPE_K5_COVEBED": "1"]).capabilities(["k5.COVEBED": false, "k5.PCMREUSE": true, "refresh": true])
        cases += 1
        if built["k5.COVEBED"] != false || built["k5.PCMREUSE"] != true || built["k5.COVESEA"] != false || built["refresh"] != true {
            failures.append("capabilities: renderer values must win and the rest follow the switches, got \(built.sorted(by: { $0.key < $1.key }))")
        }

        for failure in failures { print("FAIL LandscapeK5Checks " + failure) }
        if failures.isEmpty {
            print("PASS LandscapeK5Checks: \(cases) cases, \(names.count) names")
        } else {
            print("FAIL LandscapeK5Checks: \(failures.count) failures in \(cases) cases")
            exit(1)
        }
    }
}
