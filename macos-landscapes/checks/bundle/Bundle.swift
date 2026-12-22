import AppKit
import ImageIO
import Security
import UniformTypeIdentifiers

struct Requirement {
    let name: String
    let problems: [String]
}

@main
enum BundleChecks {
    static func main() throws {
        let paths = CommandLine.arguments.dropFirst().map { URL(fileURLWithPath: $0).resolvingSymlinksInPath() }
        guard (1...2).contains(paths.count), let app = paths.first, let bundle = Bundle(url: app), let info = bundle.infoDictionary else {
            FileHandle.standardError.write(Data("Pass the app, and optionally the installed app it replaces.\n".utf8))
            exit(64)
        }
        var requirements = [
            Requirement(name: "bundle keys", problems: keys(info)),
            Requirement(name: "icon sizes and appearances", problems: try icon(bundle, info)),
            Requirement(name: "icon pictures", problems: pictures(app)),
            Requirement(name: "menu commands", problems: try commands(bundle)),
            Requirement(name: "credits and license", problems: credits(bundle)),
            Requirement(name: "readable by every user", problems: access(app)),
            Requirement(name: "signature", problems: signature(app))
        ]
        if paths.count == 2 {
            requirements.append(Requirement(name: "same owner as the installed app", problems: owner(app, installed: paths[1])))
            requirements.append(Requirement(name: "version rises", problems: rise(info, over: Bundle(url: paths[1])?.infoDictionary)))
        }
        for requirement in requirements {
            print(requirement.problems.isEmpty ? "PASS \(requirement.name)" : "FAIL \(requirement.name): " + requirement.problems.joined(separator: "; "))
        }
        exit(requirements.allSatisfy(\.problems.isEmpty) ? 0 : 1)
    }

    static func keys(_ info: [String: Any]) -> [String] {
        let identity = ["CFBundleIdentifier": "com.sittingmongoose.AACLandscapes", "CFBundleName": "AAC Landscapes",
                        "CFBundleDisplayName": "AAC Landscapes", "CFBundleExecutable": "AACLandscapes",
                        "CFBundlePackageType": "APPL", "CFBundleDevelopmentRegion": "en", "NSPrincipalClass": "NSApplication"]
        var problems = identity.filter { info[$0] as? String != $1 }.keys.sorted().map { $0 + " is wrong or missing" }
        for key in ["NSHumanReadableCopyright", "NSCameraUsageDescription", "LSMinimumSystemVersion"] where (info[key] as? String ?? "").isEmpty {
            problems.append(key + " is missing")
        }
        if (info["LSApplicationCategoryType"] as? String)?.hasPrefix("public.app-category.") != true { problems.append("no category") }
        if (info["CFBundleShortVersionString"] as? String)?.wholeMatch(of: /\d+(\.\d+){1,2}/) == nil { problems.append("no version") }
        if (info["CFBundleVersion"] as? String)?.wholeMatch(of: /20\d\d\.\d{3,4}\.\d{1,6}/) == nil { problems.append("the build number does not come from the build") }
        return problems
    }

    static func icon(_ bundle: Bundle, _ info: [String: Any]) throws -> [String] {
        guard let name = info["CFBundleIconName"] as? String, let file = info["CFBundleIconFile"] as? String else { return ["Info.plist names no icon"] }
        guard let catalog = bundle.url(forResource: "Assets", withExtension: "car"), let fallback = bundle.url(forResource: file, withExtension: "icns"),
              let pictures = CGImageSourceCreateWithURL(fallback as CFURL, nil) else { return ["the icon files are missing"] }
        let rows = try inventory(catalog).filter { $0["Name"] as? String == name }
        let appearances = Set(rows.filter { $0["AssetType"] as? String == "IconImageStack" }.compactMap { $0["Appearance"] as? String })
        let sizes = Set(rows.filter { $0["AssetType"] as? String == "Icon Image" }.compactMap { $0["PixelWidth"] as? Int })
        let small = Set((0..<CGImageSourceGetCount(pictures)).compactMap { CGImageSourceCreateImageAtIndex(pictures, $0, nil)?.width })
        let looks = ["NSAppearanceNameAqua": "light", "NSAppearanceNameDarkAqua": "dark", "ISAppearanceTintable": "tinted and clear"]
        return looks.filter { !appearances.contains($0.key) }.values.sorted().map { "no \($0) icon" }
            + [32, 64, 128, 256, 512, 1024].filter { !sizes.contains($0) }.map { "no \($0) px picture in the catalog" }
            + [16, 32, 128, 256].filter { !small.contains($0) }.map { "no \($0) px picture in the icns file" }
    }

    private static func inventory(_ catalog: URL) throws -> [[String: Any]] {
        let tool = Process(), output = Pipe()
        tool.executableURL = URL(fileURLWithPath: "/usr/bin/assetutil")
        tool.arguments = ["--info", catalog.path]
        tool.standardOutput = output
        try tool.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        tool.waitUntilExit()
        return try JSONSerialization.jsonObject(with: data) as? [[String: Any]] ?? []
    }

    static func pictures(_ app: URL) -> [String] {
        let own = NSWorkspace.shared.icon(forFile: app.path), blank = NSWorkspace.shared.icon(for: .applicationBundle)
        return [16, 32, 128, 512].flatMap { size -> [String] in
            guard let shown = pixels(own, size), let empty = pixels(blank, size) else { return ["\(size) px cannot be drawn"] }
            return shown == empty ? ["\(size) px is the blank placeholder"] : []
        }
    }

    private static func pixels(_ image: NSImage, _ size: Int) -> Data? {
        guard let canvas = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4,
                                            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: size * 4, bitsPerPixel: 32),
              let context = NSGraphicsContext(bitmapImageRep: canvas) else { return nil }
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = context
        image.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
        return canvas.bitmapData.map { Data(bytes: $0, count: size * size * 4) }
    }

    static func commands(_ bundle: Bundle) throws -> [String] {
        guard let executable = bundle.executableURL else { return ["no executable"] }
        let code = try Data(contentsOf: executable, options: .mappedIfSafe)
        let expected = ["About": "orderFrontStandardAboutPanelWithOptions:", "Hide": "hide:", "Hide Others": "hideOtherApplications:",
                        "Show All": "unhideAllApplications:", "Quit": "terminate:", "Close": "performClose:"]
        return expected.filter { code.range(of: Data([0]) + Data($1.utf8) + Data([0])) == nil }.keys.sorted().map { "no \($0) command" }
    }

    static func credits(_ bundle: Bundle) -> [String] {
        ["THIRD-PARTY-NOTICES.txt", "LICENSE"].filter { name in
            guard let file = bundle.resourceURL?.appendingPathComponent(name), let text = try? String(contentsOf: file, encoding: .utf8) else { return true }
            return text.isEmpty
        }.map { $0 + " is missing" }
    }

    static func access(_ app: URL) -> [String] {
        let files = FileManager.default
        guard let paths = files.enumerator(atPath: app.path) else { return ["the app cannot be read"] }
        let closed = ([""] + paths.compactMap { $0 as? String }).filter { path in
            guard let attributes = try? files.attributesOfItem(atPath: app.path + "/" + path), let mode = attributes[.posixPermissions] as? Int else { return true }
            let needed = attributes[.type] as? FileAttributeType == .typeDirectory || path.hasPrefix("Contents/MacOS/") ? 0o555 : 0o444
            return mode & needed != needed
        }
        return closed.isEmpty ? [] : ["\(closed.count) files or folders are closed to other users"]
    }

    static func signature(_ app: URL) -> [String] {
        guard let code = signed(app) else { return ["not signed"] }
        var problems = [String]()
        let strict = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode)
        if SecStaticCodeCheckValidity(code, strict, nil) != errSecSuccess { problems.append("the signature does not match the files") }
        var details: CFDictionary?
        SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &details)
        let certificates = (details as? [String: Any])?[kSecCodeInfoCertificates as String] as? [SecCertificate] ?? []
        if certificates.isEmpty { problems.append("no certificate") }
        return problems
    }

    static func owner(_ app: URL, installed: URL) -> [String] {
        guard let new = signed(app), let old = signed(installed), let expected = requirement(old), let returned = requirement(new) else { return ["no signing requirement"] }
        var problems = [String]()
        if SecStaticCodeCheckValidity(new, [], expected) != errSecSuccess { problems.append("macOS would ask for the camera again") }
        if SecStaticCodeCheckValidity(old, [], returned) != errSecSuccess { problems.append("the installed app would not be accepted back") }
        return problems
    }

    static func rise(_ info: [String: Any], over installed: [String: Any]?) -> [String] {
        func number(_ values: [String: Any]?) -> String { values?["CFBundleVersion"] as? String ?? "0" }
        let new = number(info), old = number(installed)
        return new.compare(old, options: .numeric) == .orderedDescending ? [] : ["build \(new) does not follow build \(old)"]
    }

    private static func signed(_ app: URL) -> SecStaticCode? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess else { return nil }
        return code
    }

    private static func requirement(_ code: SecStaticCode) -> SecRequirement? {
        var requirement: SecRequirement?
        guard SecCodeCopyDesignatedRequirement(code, [], &requirement) == errSecSuccess else { return nil }
        return requirement
    }
}
