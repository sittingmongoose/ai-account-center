import Foundation
import JavaScriptCore

@main
struct GlacierChecks {
    static func main() {
        let context = JSContext()!
        GlacierSurface.install(in: context)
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
        let run = evaluate("(native, index) => bench(fixtures[index],native)")
        var web = [Double](), native = [Double]()
        for round in 0..<12 {
            for enabled in [round.isMultiple(of: 2), !round.isMultiple(of: 2)] {
                let start = DispatchTime.now().uptimeNanoseconds
                let result = run.call(withArguments: [enabled, round % 2])
                let ms = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
                if let exception = context.exception { fatalError(exception.toString()) }
                precondition(result!.toInt32() > 0)
                if round == 0 { continue }
                if enabled { native.append(ms) } else { web.append(ms) }
            }
        }
        for (label, times) in [("JS", web), ("Swift", native)] {
            let sorted = times.sorted()
            print(label, "ribbon ms min/median/max", sorted.first!, sorted[sorted.count / 2], sorted.last!)
        }
    }
}
