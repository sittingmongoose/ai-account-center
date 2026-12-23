@MainActor
final class DemoController {
    typealias Message = [String: Any]
    static weak var instance: DemoController?

    func log(_ fields: Message) {}
}
