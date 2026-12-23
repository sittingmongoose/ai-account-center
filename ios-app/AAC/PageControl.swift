import Foundation

enum PageControl: String {
    case address

    static let question = """
        if (document.readyState === 'loading') {
            await new Promise(parsed => document.addEventListener('DOMContentLoaded', parsed, {once: true}));
        }
        return document.querySelector('meta[name=aac-app-controls]')?.content ?? '';
        """

    static func offered(_ answer: Any?) -> Set<PageControl> {
        Set((answer as? String ?? "").split(separator: " ").compactMap { PageControl(rawValue: String($0)) })
    }

    init?(message: Any) {
        guard let fields = message as? [String: Any], let action = fields["action"] as? String else { return nil }
        self.init(rawValue: action)
    }
}

enum PageLayout {
    case awaited, wholeGlass, aboveBar

    init(offering controls: Set<PageControl>) {
        self = controls.contains(.address) ? .wholeGlass : .aboveBar
    }
}
