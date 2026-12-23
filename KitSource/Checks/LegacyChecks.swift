import CoreGraphics
import simd

@MainActor
final class DemoController {
    var travelSetting = HeadTravel.usual
    var looks = LandscapeLooks.folded()
    let testingDepth = false

    func plan() {}
    func styleDepth() {}
    func updateButtons() {}

    var rows: [StudioMenuItem] { legacyExperimentsSections().flatMap(\.items) }
    var experiments: [String: Bool] {
        Dictionary(uniqueKeysWithValues: rows.compactMap { row in
            if case .value(_, let on) = row.accessory { (row.id, on) } else { nil }
        })
    }
    func tap(_ id: String) { rows.first { $0.id == id }!.action!() }
}

@main
enum LegacyChecks {
    @MainActor static func main() {
        let reset = "Legacy.Reset", all = DemoController().experiments.keys.sorted()
        precondition(all.count == 5, "The menu offers \(all.count) experiments")
        precondition(!DemoController().rows.contains { $0.id == reset }, "The menu offers a reset with nothing to reset")
        for chosen in all.map({ [$0] }) + [all] {
            let demo = DemoController()
            demo.travelSetting = .gentle
            demo.looks = LandscapeLooks(["rim", "paneShadows"])
            chosen.forEach(demo.tap)
            precondition(chosen.allSatisfy { demo.experiments[$0] == true }, "\(chosen) cannot be switched on")
            demo.tap(reset)
            let left = demo.experiments.filter(\.value).keys.sorted()
            precondition(left.isEmpty, "\(left) stays on after the reset")
            precondition(!demo.rows.contains { $0.id == reset }, "The reset is still offered")
            precondition(chosen.contains("Legacy.steady") || demo.travelSetting == .gentle, "The reset changed the head movement")
            precondition(chosen.contains("Legacy.lattice") || demo.looks.glassLook == "rim", "The reset changed the frame")
            precondition(demo.looks.depthLooksOn == ["paneShadows"], "The reset changed the shading")
        }
        print("PASS experimental looks and their reset, \(all.count) alone and together")
    }
}
