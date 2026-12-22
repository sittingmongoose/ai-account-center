import AppKit

extension Checks {
    @MainActor
    private final class Owner: MacMenuOwner {
        var menuState: MacMenuState?
        var chosen = [MacAction]()
        func act(_ action: MacAction) { chosen.append(action) }
    }

    private static let testWords = ["bench", "capacity", "debug", "demo", "diagnostic", "fixture", "lab", "measure", "metric",
                                    "sample", "staging", "take", "test", "trial", "aac_", "landscape_"]

    @MainActor
    static func credits(_ root: URL) throws {
        let notices = try String(contentsOf: root.appendingPathComponent("THIRD-PARTY-NOTICES.txt"), encoding: .utf8)
        let window = Bundle(url: root).flatMap { MacMenu.about(in: $0)[.credits] as? NSAttributedString }?.string ?? ""
        precondition(window.split(whereSeparator: \.isWhitespace) == (MacCredits.opening + " " + notices).split(whereSeparator: \.isWhitespace),
                     "the About window does not show every word of the credits")
        let count = NumberFormatter()
        count.locale = Locale(identifier: "en")
        count.numberStyle = .spellOut
        precondition(window.lowercased().hasPrefix(count.string(from: MacScene.names.count as NSNumber)! + " living landscapes"))
        for word in ["dashboard", "leptos", "assets/"] { precondition(!window.lowercased().contains(word), "the About window tells about \(word)") }
        let wrapped = "Permission is hereby granted, free of charge, to any person who gets"
        precondition(MacCredits.paragraphs(wrapped + "\na copy\n\nMaker - Wind\nhttps://example.org/" + wrapped + "\nMaker - Rain")
                     == wrapped + " a copy\n\nMaker - Wind\nhttps://example.org/" + wrapped + "\nMaker - Rain")
        precondition(MacCredits.paragraphs(wrapped + "\n- first\n- second\n  https://example.org") == wrapped + "\n- first\n- second\nhttps://example.org")
    }

    @MainActor
    static func menu() {
        _ = NSApplication.shared
        let name = "AAC Landscapes"
        let owner = Owner()
        let menu = MacMenu(name: name, owner: owner)
        let menus = menu.bar.items.compactMap(\.submenu)
        precondition(menus.map(\.title) == [name, "Landscape", "View", "Window"])
        precondition(UserDefaults.standard.object(forKey: "NSFullScreenMenuItemEverywhere") as? Bool == false)
        let items = menus.flatMap(\.items).filter { !$0.isSeparatorItem }

        for title in menus.map(\.title) + items.map(\.title) {
            let words = title.lowercased()
            precondition(!title.isEmpty && !testWords.contains { words.contains($0) }, "test-only text in the menu bar: \(title)")
        }

        let standard: [(String, Selector, String, NSEvent.ModifierFlags)] = [
            ("Hide \(name)", #selector(NSApplication.hide(_:)), "h", .command),
            ("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]),
            ("Show All", #selector(NSApplication.unhideAllApplications(_:)), "", .command),
            ("Quit \(name)", #selector(NSApplication.terminate(_:)), "q", .command),
            ("Close", #selector(NSWindow.performClose(_:)), "w", .command)
        ]
        for (title, action, key, modifiers) in standard {
            let found = items.filter { $0.title == title }
            precondition(found.count == 1 && found[0].action == action && found[0].target == nil, title)
            precondition(found[0].keyEquivalent == key && found[0].keyEquivalentModifierMask == modifiers, title)
        }
        precondition(items.first?.title == "About \(name)" && items.first?.target === menu)
        let shortcuts = items.filter { !$0.keyEquivalent.isEmpty }.map { "\($0.keyEquivalentModifierMask.rawValue) \($0.keyEquivalent)" }
        precondition(Set(shortcuts).count == shortcuts.count, "two menu commands share a shortcut")

        let choices = items.compactMap { item in (item.representedObject as? MacAction).map { (item, $0) } }
        precondition(choices.count == items.count - standard.count - 1)
        let offered = MacScene.order.indices.map(MacAction.scene) + [.step(-1), .step(1), .replay, .detail, .tour, .camera, .hands, .center, .sound, .controls]
        precondition(choices.map(\.1) == offered)
        for (index, name) in MacScene.names.enumerated() { precondition(choices[index].0.title == name) }

        for (item, _) in choices { precondition(!menu.validateMenuItem(item) && item.state == .off, "\(item.title) without a landscape") }
        precondition(menu.validateMenuItem(items[0]))

        func selected(_ state: MacMenuState) -> [String] {
            owner.menuState = state
            for (item, _) in choices { _ = menu.validateMenuItem(item) }
            return choices.filter { $0.0.state == .on }.map(\.0.title)
        }
        func enabled(_ action: MacAction, _ state: MacMenuState) -> Bool {
            owner.menuState = state
            return choices.contains { $0.1 == action && menu.validateMenuItem($0.0) }
        }
        precondition(selected(MacMenuState(scene: 3)) == [MacScene.names[3], "Controls"])
        precondition(selected(MacMenuState(scene: 7, detail: true, touring: true, requesting: true, controls: false))
                     == [MacScene.names[7], "Detail", "Tour", "Follow"])
        precondition(selected(MacMenuState(tracking: true, hands: true)) == [MacScene.names[0], "Follow", "Hands", "Controls"])
        precondition(!enabled(.hands, MacMenuState(requesting: true, hands: true)) && enabled(.hands, MacMenuState(tracking: true)))
        precondition(!enabled(.sound, MacMenuState(controls: false)) && enabled(.sound, MacMenuState()))
        precondition(enabled(.controls, MacMenuState(controls: false)))

        for (item, action) in choices {
            owner.chosen = []
            precondition(NSApp.sendAction(item.action!, to: item.target, from: item))
            precondition(owner.chosen == [action], item.title)
        }
        print("PASS Mac menu bar: standard commands, landscapes, state and wording")
    }
}
