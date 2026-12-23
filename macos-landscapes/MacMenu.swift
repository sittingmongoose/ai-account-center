import AppKit

struct MacMenuState {
    var scene = 0
    var detail = false
    var touring = false
    var requesting = false
    var tracking = false
    var hands = false
    var controls = true
}

enum MacCredits {
    static let opening = "Eight living landscapes behind the glass of your Mac, drawn for where you look from."
    private static let wrappedLine = 60

    static func paragraphs(_ notices: String) -> String {
        var paragraphs = [String]()
        var continues = false
        for source in notices.components(separatedBy: "\n") {
            let line = source.trimmingCharacters(in: .whitespaces)
            let address = line.hasPrefix("http")
            if continues, !line.isEmpty, !address, !line.hasPrefix("- ") {
                paragraphs[paragraphs.count - 1] += " " + line
            } else {
                paragraphs.append(line)
            }
            continues = line.count >= wrappedLine && !address
        }
        return paragraphs.joined(separator: "\n").trimmingCharacters(in: .newlines)
    }
}

@MainActor
protocol MacMenuOwner: AnyObject {
    var menuState: MacMenuState? { get }
    func act(_ action: MacAction)
}

@MainActor
final class MacMenu: NSObject, NSMenuItemValidation {
    let bar = NSMenu()
    private weak var owner: (any MacMenuOwner)?

    init(name: String, owner: any MacMenuOwner) {
        self.owner = owner
        super.init()
        UserDefaults.standard.register(defaults: ["NSFullScreenMenuItemEverywhere": false])
        let about = system("About " + name, #selector(showAbout(_:)))
        about.target = self
        let others = system("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h")
        others.keyEquivalentModifierMask = [.command, .option]
        add(name, [
            about,
            .separator(),
            system("Hide " + name, #selector(NSApplication.hide(_:)), "h"),
            others,
            system("Show All", #selector(NSApplication.unhideAllApplications(_:))),
            .separator(),
            system("Quit " + name, #selector(NSApplication.terminate(_:)), "q")
        ])
        add("Landscape", MacScene.names.indices.map { landscape(MacScene.names[$0], .scene($0)) } + [
            .separator(),
            landscape("Previous", .step(-1)),
            landscape("Next", .step(1)),
            landscape("Replay", .replay)
        ])
        add("View", [
            landscape("Detail", .detail),
            landscape("Tour", .tour),
            .separator(),
            landscape("Follow", .camera),
            landscape("Hands", .hands),
            landscape("Center", .center),
            .separator(),
            landscape("Sound", .sound),
            landscape("Controls", .controls)
        ])
        add("Window", [system("Close", #selector(NSWindow.performClose(_:)), "w")])
    }

    private func add(_ title: String, _ items: [NSMenuItem]) {
        let menu = NSMenu(title: title)
        menu.items = items
        let entry = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        entry.submenu = menu
        bar.addItem(entry)
    }

    private func system(_ title: String, _ action: Selector, _ key: String = "") -> NSMenuItem {
        NSMenuItem(title: title, action: action, keyEquivalent: key)
    }

    private func landscape(_ title: String, _ action: MacAction) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: #selector(choose(_:)), keyEquivalent: "")
        item.target = self
        item.representedObject = action
        return item
    }

    @objc private func choose(_ item: NSMenuItem) {
        guard let action = item.representedObject as? MacAction else { return }
        owner?.act(action)
    }

    @objc private func showAbout(_ sender: Any?) {
        NSApp.orderFrontStandardAboutPanel(options: Self.about(in: .main))
    }

    static func about(in bundle: Bundle) -> [NSApplication.AboutPanelOptionKey: Any] {
        guard let file = bundle.url(forResource: "THIRD-PARTY-NOTICES", withExtension: "txt"),
              let notices = try? String(contentsOf: file, encoding: .utf8) else { return [:] }
        let centered = NSMutableParagraphStyle()
        centered.alignment = .center
        let credits = NSMutableAttributedString(string: MacCredits.opening, attributes: [.paragraphStyle: centered])
        credits.append(NSAttributedString(string: "\n\n" + MacCredits.paragraphs(notices)))
        credits.addAttributes([.font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize), .foregroundColor: NSColor.labelColor],
                              range: NSRange(location: 0, length: credits.length))
        return [.credits: credits]
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let action = item.representedObject as? MacAction else { return true }
        guard let state = owner?.menuState else {
            item.state = .off
            return false
        }
        item.state = Self.selected(action, in: state) ? .on : .off
        switch action {
        case .hands: return state.tracking
        case .sound: return state.controls
        default: return true
        }
    }

    private static func selected(_ action: MacAction, in state: MacMenuState) -> Bool {
        switch action {
        case .scene(let index): index == state.scene
        case .detail: state.detail
        case .tour: state.touring
        case .camera: state.tracking || state.requesting
        case .hands: state.tracking && state.hands
        case .controls: state.controls
        case .step, .rotate, .replay, .center, .sound, .quit: false
        }
    }
}
