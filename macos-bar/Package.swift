// swift-tools-version:6.2
import PackageDescription

let package = Package(
  name: "CCSBar",
  platforms: [.macOS(.v26)],
  products: [
    .executable(name: "CCSBar", targets: ["CCSBarApp"]),
    .executable(name: "ccs-bar-check", targets: ["CCSBarCheck"]),
  ],
  targets: [
    .target(name: "CCSBarCore"),
    .executableTarget(name: "CCSBarApp", dependencies: ["CCSBarCore"]),
    .executableTarget(name: "CCSBarCheck", dependencies: ["CCSBarCore"]),
  ],
  swiftLanguageModes: [.v5]
)
