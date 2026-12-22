struct MenuOptionDescriptor {
    let key: String
    let title: String
    let subtitle: String
}

struct LandscapeLooks {
    static let everydayGlassLooks: [MenuOptionDescriptor] = [
        MenuOptionDescriptor(key: "margin", title: "Dark margin", subtitle: "The scene spills over a dark border"),
        MenuOptionDescriptor(key: "rim", title: "Frame in close-ups", subtitle: "Rim stays visible up close"),
        MenuOptionDescriptor(key: "", title: "Standard rim", subtitle: "Rim hides in close-ups")
    ]
    static let legacyGlassLooks: [MenuOptionDescriptor] = [
        MenuOptionDescriptor(key: "lattice", title: "Dots on glass", subtitle: "Experimental glass dot lattice")
    ]
    static let workingDepthLooks: [MenuOptionDescriptor] = [
        MenuOptionDescriptor(key: "paneShadows", title: "Shadows on both panes", subtitle: "Cast shadows across wall and floor"),
        MenuOptionDescriptor(key: "contactShading", title: "Contact shading", subtitle: "Grounding shade where shapes meet"),
        MenuOptionDescriptor(key: "closeupBase", title: "Close-up base at glass", subtitle: "Keep close-up base anchored at glass")
    ]
    static let legacyDepthLooks: [MenuOptionDescriptor] = [
        MenuOptionDescriptor(key: "midGlass", title: "Glass through middle", subtitle: "Experimental mid-pane plane"),
        MenuOptionDescriptor(key: "deepSpace", title: "Deep space behind wall", subtitle: "Experimental deep wall recess"),
        MenuOptionDescriptor(key: "deepSpacePreview", title: "Deep space, deeper preview", subtitle: "Experimental deeper recess preview")
    ]
    static let allGlassLookKeys = Set((everydayGlassLooks + legacyGlassLooks).map(\.key))
    static let allDepthLookKeys = Set((workingDepthLooks + legacyDepthLooks).map(\.key))
    static let legacyDepthLookKeys = Set(legacyDepthLooks.map(\.key))

    static let foldedGlass = "margin"
    static let standardKey = "standard"

    static func folded(_ keys: [String] = []) -> LandscapeLooks {
        LandscapeLooks([foldedGlass] + keys)
    }

    var glassLook = ""
    var depthLooksOn = Set<String>()

    static func keys(_ config: [String: String]) -> [String] {
        (config["LANDSCAPE_LOOKS"] ?? "").split(separator: ",").map(String.init)
    }

    init(_ keys: [String] = []) {
        for key in keys {
            if key == Self.standardKey { glassLook = "" }
            if Self.allGlassLookKeys.contains(key) { glassLook = key }
            if Self.allDepthLookKeys.contains(key) { depthLooksOn.insert(key) }
        }
    }

    func apply(to config: inout [String: Any], share: Double?, even: Bool) {
        CameraMount.setTravel(in: &config, share: share, even: even)
        if !glassLook.isEmpty { config["reference"] = glassLook }
        for key in depthLooksOn { config[key] = true }
    }
}
