import Foundation

public enum TrayLaunch: Equatable, Sendable {
  case gui
  case reviewR2
  case checkSignIn
  case checkMenuBarPrefs
  case checkNativeTooltips(String)
  case checkHoverOcclusion(String)
  case checkMeterGeometry(String)
  case checkNativePacks(String, String)
  case renderPreview(String, String, [String])
  case selfTest(String)
  case toggleTest(String)
  case e2e([String])
  case clickAt(Double, Double)
}

public struct TrayLaunchError: Error, Equatable, CustomStringConvertible, Sendable {
  public let description: String

  public init(_ description: String) {
    self.description = description
  }
}

public enum TrayCommandLine {
  private static let renderFlags: Set<String> = [
    "--dark", "--light", "--settings", "--plain", "--connect", "--reduce-transparency", "--increase-contrast",
  ]

  public static func parse(_ rawArguments: [String]) -> Result<TrayLaunch, TrayLaunchError> {
    var arguments: [String] = []
    var index = 0
    while index < rawArguments.count {
      let argument = rawArguments[index]
      if argument.hasPrefix("-Apple") || argument.hasPrefix("-NS") {
        if index + 1 < rawArguments.count, !rawArguments[index + 1].hasPrefix("-") {
          index += 2
          continue
        }
      }
      arguments.append(argument)
      index += 1
    }
    guard let command = arguments.first else { return .success(.gui) }
    func extra(_ index: Int) -> Result<TrayLaunch, TrayLaunchError> {
      let argument = arguments[index]
      return .failure(TrayLaunchError(argument.hasPrefix("--") ? "Unknown option: \(argument)" : "Unexpected argument: \(argument)"))
    }
    func exact(_ count: Int, usage: String, _ launch: () -> TrayLaunch) -> Result<TrayLaunch, TrayLaunchError> {
      if arguments.count == count { return .success(launch()) }
      if arguments.count > count { return extra(count) }
      return .failure(TrayLaunchError("Usage: CCSBar \(usage)"))
    }
    switch command {
    case "--check-review-r2":
      return exact(1, usage: "--check-review-r2") { .reviewR2 }
    case "--check-signin":
      return exact(1, usage: "--check-signin") { .checkSignIn }
    case "--check-menu-bar-prefs":
      return exact(1, usage: "--check-menu-bar-prefs") { .checkMenuBarPrefs }
    case "--check-native-tooltips":
      return exact(2, usage: "--check-native-tooltips <fixture>") { .checkNativeTooltips(arguments[1]) }
    case "--check-hover-occlusion":
      return exact(2, usage: "--check-hover-occlusion <fixture>") { .checkHoverOcclusion(arguments[1]) }
    case "--check-meter-geometry":
      return exact(2, usage: "--check-meter-geometry <fixture>") { .checkMeterGeometry(arguments[1]) }
    case "--check-native-packs":
      return exact(3, usage: "--check-native-packs <fixture> <output>") {
        .checkNativePacks(arguments[1], arguments[2])
      }
    case "--self-test":
      return exact(2, usage: "--self-test <fixture>") { .selfTest(arguments[1]) }
    case "--toggle-test":
      return exact(2, usage: "--toggle-test <fixture>") { .toggleTest(arguments[1]) }
    case "--render-preview":
      guard arguments.count >= 3 else {
        return .failure(TrayLaunchError("Usage: CCSBar --render-preview <fixture> <output> [options]"))
      }
      for option in arguments.dropFirst(3) {
        if renderFlags.contains(option) { continue }
        if option.hasPrefix("--width=") {
          if Double(option.dropFirst("--width=".count)).map({ $0.isFinite }) == true { continue }
          return .failure(TrayLaunchError("Invalid option: \(option)"))
        }
        if option.hasPrefix("--details=") || option.hasPrefix("--signin=") || option.hasPrefix("--hover=") { continue }
        return .failure(TrayLaunchError("Unknown option: \(option)"))
      }
      return .success(.renderPreview(arguments[1], arguments[2], Array(arguments.dropFirst(3))))
    case "--e2e":
      guard arguments.count >= 2 else {
        return .failure(TrayLaunchError("Usage: CCSBar --e2e <sandbox address> <phase>"))
      }
      if arguments.count > 3 { return extra(3) }
      return .success(.e2e(Array(arguments.dropFirst(1))))
    case "--click-at":
      if arguments.count > 3 { return extra(3) }
      guard arguments.count == 3 else {
        return .failure(TrayLaunchError("Usage: CCSBar --click-at <x> <y>"))
      }
      guard let x = Double(arguments[1]), let y = Double(arguments[2]), x.isFinite, y.isFinite else {
        return .failure(TrayLaunchError("Invalid coordinates for --click-at"))
      }
      return .success(.clickAt(x, y))
    default:
      return .failure(TrayLaunchError("Unknown option: \(command)"))
    }
  }
}
