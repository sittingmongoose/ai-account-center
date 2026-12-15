import Foundation
import JavaScriptCore

@main
struct FlockChecks {
    static func main() {
        let context = JSContext()!
        LandscapeShadows.installNormals(in: context, compute: GlacierSurface.normals)
        let source = FileHandle.standardInput.readDataToEndOfFile()
        let result = context.evaluateScript(String(decoding: source, as: UTF8.self))
        if let exception = context.exception { fatalError(exception.toString()) }
        guard let result, result.toInt32() > 0 else { fatalError("Missing flight normals") }
        print("Matched", result.toInt32(), "float components across both index formats")
    }
}
