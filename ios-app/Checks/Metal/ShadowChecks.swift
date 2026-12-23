import Foundation
import JavaScriptCore

@main
struct ShadowChecks {
    static func main() {
        let context = JSContext()!
        LandscapeShadows.install(in: context)
        func evaluate(_ script: String) -> JSValue {
            let result = context.evaluateScript(script)
            if let exception = context.exception { fatalError(exception.toString()) }
            return result!
        }
        let source = FileHandle.standardInput.readDataToEndOfFile()
        _ = evaluate(String(decoding: source, as: UTF8.self))
        _ = evaluate("bridgeChecks()")
        for i in 0..<evaluate("fixtures.length").toInt32() {
            print(evaluate("compare(fixtures[\(i)])").toString()!)
        }
        for i in 0...1 {
            let name = evaluate("fixtures[\(i)].name").toString()!
            let run = evaluate("()=>render(fixtures[\(i)]).length")
            var times = [[Double](), [Double]()]
            for round in 0..<13 {
                for mode in [round % 2, 1 - round % 2] {
                    _ = evaluate("configure(\(mode == 1))")
                    let start = DispatchTime.now().uptimeNanoseconds
                    let result = run.call(withArguments: [])
                    let ms = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
                    if let exception = context.exception { fatalError(exception.toString()) }
                    precondition(result!.toInt32() > 0)
                    if round >= 2 { times[mode].append(ms) }
                }
            }
            for (j, label) in ["JS", "Swift"].enumerated() {
                let sorted = times[j].sorted()
                print(name, label, "ms min/median/max", sorted.first!, sorted[sorted.count / 2], sorted.last!)
            }
        }
    }
}
