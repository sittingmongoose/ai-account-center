import SwiftUI
import AppKit
import CCSBarCore

enum TrayMetrics {
  static let panelRadius: CGFloat = 20
  static let groupRadius: CGFloat = 12
  static let rowRadius: CGFloat = 8
  static let groupInset: CGFloat = 4
  static let sectionGap: CGFloat = 12
  static let sectionHeaderTop: CGFloat = 6
  static let markColumn: CGFloat = 22
  static let identityColumn: CGFloat = 168
  static let antigravityIdentityColumn: CGFloat = 158
  static let columnGap: CGFloat = 13
  static let antigravityColumnGap: CGFloat = 8
  static let actionSlot: CGFloat = 100
  static let claudeSlot: CGFloat = 64
  static let openButton: CGFloat = 28
  static let openPairGap: CGFloat = 8
  static let check: CGFloat = 18
  static let checkGap: CGFloat = 6
  static var activeLabelInset: CGFloat { check + checkGap }
  static let rowLeading: CGFloat = 8
  static let rowTrailing: CGFloat = 6
  static let chevronColumn: CGFloat = 14
  static let footerControl: CGFloat = 34
}

struct TrayPalette {
  let scheme: ColorScheme
  let reduceTransparency: Bool
  let increasedContrast: Bool

  init(_ scheme: ColorScheme, reduceTransparency: Bool = false, increasedContrast: Bool = false) {
    self.scheme = scheme
    self.reduceTransparency = reduceTransparency
    self.increasedContrast = increasedContrast
  }

  private var dark: Bool { scheme == .dark }
  private static func hex(_ value: UInt32, _ alpha: Double = 1) -> Color {
    Color(.sRGB, red: Double((value >> 16) & 0xFF) / 255, green: Double((value >> 8) & 0xFF) / 255,
      blue: Double(value & 0xFF) / 255, opacity: alpha)
  }

  var accent: Color { dark ? Self.hex(0x86ABFF) : Self.hex(0x2552CC) }
  var accentText: Color { dark ? Self.hex(0x9BBAFF) : Self.hex(0x2149B8) }
  var accentInk: Color { dark ? Self.hex(0x0B1424) : .white }
  var goodText: Color { dark ? Self.hex(0x5AD3BF) : Self.hex(0x1C7D6E) }

  var label: Color { dark ? Color.white.opacity(0.94) : Color.black.opacity(0.86) }
  var label2: Color {
    if increasedContrast { return label }
    return dark ? Self.hex(0xEBEBF5, 0.84) : Self.hex(0x1C1C24, 0.74)
  }
  var label3: Color {
    if increasedContrast { return label2 }
    return dark ? Self.hex(0xEBEBF5, 0.74) : Self.hex(0x1C1C24, 0.62)
  }
  var label4: Color { dark ? Self.hex(0xEBEBF5, 0.34) : Self.hex(0x1C1C24, 0.38) }
  var separator: Color {
    if reduceTransparency || increasedContrast { return Color(nsColor: .separatorColor) }
    return dark ? Color.white.opacity(0.09) : Color.black.opacity(0.09)
  }

  var group: Color {
    if reduceTransparency { return solidGroup }
    return dark ? Color.white.opacity(0.055) : Color.white.opacity(0.34)
  }
  var solidGroup: Color { dark ? Self.hex(0x2D2E33) : Self.hex(0xFFFFFF) }

  var section: Color {
    if reduceTransparency { return solidGroup }
    return dark ? Color.white.opacity(0.085) : Color.white.opacity(0.6)
  }
  var sectionEdge: Color {
    if increasedContrast { return label4 }
    if reduceTransparency { return dark ? Color.white.opacity(0.12) : Color.black.opacity(0.12) }
    return dark ? Color.white.opacity(0.10) : Color.black.opacity(0.07)
  }
  var rowHover: Color { dark ? Color.white.opacity(0.07) : Self.hex(0x767680, 0.11) }
  var controlInner: Color { dark ? Color.white.opacity(0.09) : Self.hex(0x767680, 0.14) }

  var track: Color {
    if reduceTransparency { return dark ? Self.hex(0x45464C) : Self.hex(0xDADDE2) }
    if increasedContrast { return dark ? Self.hex(0x8C8C96, 0.42) : Self.hex(0x767680, 0.32) }
    return dark ? Self.hex(0x8C8C96, 0.30) : Self.hex(0x767680, 0.20)
  }
  var trackHover: Color { dark ? Self.hex(0x8C8C96, 0.40) : Self.hex(0x767680, 0.28) }
  var tick: Color { dark ? Color.black.opacity(0.35) : Color.white.opacity(0.75) }

  func fill(_ severity: MeterSeverity) -> (start: Color, end: Color) {
    switch severity {
    case .warn: return dark ? (Self.hex(0x946311), Self.hex(0xF3B743)) : (Self.hex(0xF2CD78), Self.hex(0xC98410))
    case .crit, .over: return dark ? (Self.hex(0xA1331F), Self.hex(0xFF6D50)) : (Self.hex(0xF3A28A), Self.hex(0xCF4127))
    default: return dark ? (Self.hex(0x1E7468), Self.hex(0x46C7B2)) : (Self.hex(0x8ED3C6), Self.hex(0x23907F))
    }
  }
  var over: Color { dark ? Self.hex(0xFF5C93) : Self.hex(0x8C1D48) }

  func valueText(_ severity: MeterSeverity) -> Color {
    switch severity {
    case .warn: return dark ? Self.hex(0xF5C35D) : Self.hex(0x9A6100)
    case .crit: return dark ? Self.hex(0xFF8469) : Self.hex(0xBC3219)
    case .over: return dark ? Self.hex(0xFF7AA6) : Self.hex(0x8C1D48)
    case .unavailable: return label3
    case .calm: return label
    }
  }
  var critText: Color { dark ? Self.hex(0xFF8469) : Self.hex(0xBC3219) }
  var crit: Color { dark ? Self.hex(0xFF6D50) : Self.hex(0xCF4127) }
  var calm: Color { dark ? Self.hex(0x46C7B2) : Self.hex(0x23907F) }
  var control: Color { dark ? Color.white.opacity(0.11) : Color.white.opacity(0.52) }
  var controlEdge: Color { dark ? Color.black.opacity(0.40) : Color.black.opacity(0.10) }
  var solidControl: Color { dark ? Self.hex(0x3A3B40) : Self.hex(0xFFFFFF) }
  var warnText: Color { dark ? Self.hex(0xF5C35D) : Self.hex(0x9A6100) }
  var warn: Color { dark ? Self.hex(0xF3B743) : Self.hex(0xC98410) }
}

private struct PaletteReader<Content: View>: View {
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @Environment(\.colorSchemeContrast) private var contrast
  let content: (TrayPalette) -> Content
  var body: some View {
    content(TrayPalette(scheme, reduceTransparency: reduceTransparency, increasedContrast: contrast == .increased))
  }
}

func withPalette<Content: View>(@ViewBuilder _ content: @escaping (TrayPalette) -> Content) -> some View {
  PaletteReader(content: content)
}

struct GroupPlatter: ViewModifier {
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @Environment(\.colorSchemeContrast) private var contrast
  var padding: CGFloat = TrayMetrics.groupInset

  func body(content: Content) -> some View {
    let palette = TrayPalette(scheme, reduceTransparency: reduceTransparency, increasedContrast: contrast == .increased)
    let shape = RoundedRectangle(cornerRadius: TrayMetrics.groupRadius, style: .continuous)
    return content
      .padding(padding)
      .background(palette.group, in: shape)
      .overlay {
        if reduceTransparency || contrast == .increased { shape.strokeBorder(palette.separator, lineWidth: 0.5) }
      }
      .containerShape(shape)
  }
}

extension View {
  func groupPlatter(padding: CGFloat = TrayMetrics.groupInset) -> some View { modifier(GroupPlatter(padding: padding)) }
}

struct SectionPlatter: ViewModifier {
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @Environment(\.colorSchemeContrast) private var contrast

  func body(content: Content) -> some View {
    let palette = TrayPalette(scheme, reduceTransparency: reduceTransparency, increasedContrast: contrast == .increased)
    let shape = RoundedRectangle(cornerRadius: TrayMetrics.groupRadius, style: .continuous)
    return content
      .padding(TrayMetrics.groupInset)
      .background(palette.section, in: shape)
      .overlay(shape.strokeBorder(palette.sectionEdge, lineWidth: contrast == .increased ? 1 : 0.5))
      .containerShape(shape)
  }
}

extension View {
  func sectionPlatter() -> some View { modifier(SectionPlatter()) }
}

enum GlassShape { case capsule, circle, rounded(CGFloat) }

struct GlassControl: ViewModifier {
  var shape: GlassShape = .capsule
  var tint: Color? = nil
  @Environment(\.trayStaticRender) private var staticRender
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

  func body(content: Content) -> some View {
    switch shape {
    case .capsule: apply(content, Capsule())
    case .circle: apply(content, Circle())
    case .rounded(let radius): apply(content, RoundedRectangle(cornerRadius: radius, style: .continuous))
    }
  }

  @ViewBuilder private func apply<S: InsettableShape>(_ content: Content, _ shape: S) -> some View {
    if staticRender && reduceTransparency {
      let dark = scheme == .dark
      content
        .background(shape.fill(tint ?? .clear))
        .background(shape.fill(dark ? Color(.sRGB, red: 0x3A / 255, green: 0x3B / 255, blue: 0x40 / 255) : .white))
        .overlay(shape.strokeBorder(dark ? Color(.sRGB, red: 0xEB / 255, green: 0xEB / 255, blue: 0xF5 / 255, opacity: 0.34)
          : Color(.sRGB, red: 0x1C / 255, green: 0x1C / 255, blue: 0x24 / 255, opacity: 0.38), lineWidth: 0.5))
    } else if staticRender {
      let dark = scheme == .dark
      content
        .background(shape.fill(Color.white.opacity(dark ? 0.11 : 0.52)))
        .background(shape.fill(tint ?? .clear))
        .overlay(shape.strokeBorder(Color.black.opacity(dark ? 0.40 : 0.10), lineWidth: 0.5))
        .overlay(shape.strokeBorder(LinearGradient(colors: [Color.white.opacity(dark ? 0.35 : 0.9), .clear],
          startPoint: .top, endPoint: .center), lineWidth: 0.75))
        .shadow(color: .black.opacity(dark ? 0.25 : 0.08), radius: 3, y: 1)
    } else {
      content.glassEffect(Glass.regular.tint(tint).interactive(), in: shape)
    }
  }
}

extension View {
  func glassControl(circle: Bool = false, tint: Color? = nil) -> some View {
    modifier(GlassControl(shape: circle ? .circle : .capsule, tint: tint))
  }
  func glassControl(_ shape: GlassShape, tint: Color? = nil) -> some View { modifier(GlassControl(shape: shape, tint: tint)) }
}

extension Animation {
  static func trayValue(duration: Double = TrayMotion.meterDuration) -> Animation {
    let c = TrayMotion.valueCurve
    return .timingCurve(c.x1, c.y1, c.x2, c.y2, duration: duration)
  }
}

struct TrayGlassButton: ViewModifier {
  var prominent = false
  var tint: Color? = nil
  var large = false
  @Environment(\.trayStaticRender) private var staticRender

  func body(content: Content) -> some View {
    if staticRender {
      content.buttonStyle(PreviewGlassButtonStyle(prominent: prominent, tint: tint, large: large))
    } else if prominent {
      content.buttonStyle(.glassProminent).tint(tint).controlSize(large ? .large : .regular)
    } else {
      content.buttonStyle(.glass).controlSize(large ? .large : .regular)
    }
  }
}

private struct PreviewGlassButtonStyle: ButtonStyle {
  let prominent: Bool
  let tint: Color?
  let large: Bool
  @Environment(\.colorScheme) private var scheme

  func makeBody(configuration: Configuration) -> some View {
    let dark = scheme == .dark
    configuration.label
      .font(.system(size: 13, weight: prominent ? .semibold : .regular))
      .foregroundStyle(prominent ? (dark ? Color(.sRGB, red: 0x0B / 255, green: 0x14 / 255, blue: 0x24 / 255) : .white) : .primary)
      .padding(.horizontal, large ? 18 : 14)
      .frame(height: large ? 34 : 28)
      .background(Capsule().fill(prominent ? (tint ?? .accentColor) : Color.white.opacity(dark ? 0.11 : 0.52)))
      .overlay(Capsule().strokeBorder(Color.black.opacity(dark ? 0.40 : 0.10), lineWidth: 0.5))
  }
}

extension View {
  func trayGlassButton(prominent: Bool = false, tint: Color? = nil, large: Bool = false) -> some View {
    modifier(TrayGlassButton(prominent: prominent, tint: tint, large: large))
  }
}

private struct PopoverDismissalKey: EnvironmentKey { static let defaultValue = 0 }
extension EnvironmentValues {
  var trayPopoverDismissal: Int {
    get { self[PopoverDismissalKey.self] }
    set { self[PopoverDismissalKey.self] = newValue }
  }
}

private struct DismissedByPanel: ViewModifier {
  @Binding var isPresented: Bool
  @Environment(\.trayPopoverDismissal) private var dismissal
  func body(content: Content) -> some View {
    content.onChange(of: dismissal) { _, _ in if isPresented { isPresented = false } }
  }
}

extension View {
  func dismissedByPanel(_ isPresented: Binding<Bool>) -> some View { modifier(DismissedByPanel(isPresented: isPresented)) }
}

private struct StaticRenderKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
  var trayStaticRender: Bool {
    get { self[StaticRenderKey.self] }
    set { self[StaticRenderKey.self] = newValue }
  }
}

private struct PreviewHoverKey: EnvironmentKey { static let defaultValue: String? = nil }
extension EnvironmentValues {
  var trayPreviewHover: String? {
    get { self[PreviewHoverKey.self] }
    set { self[PreviewHoverKey.self] = newValue }
  }
}

struct PanelScroll<Content: View>: View {
  @Environment(\.trayStaticRender) private var staticRender
  @ViewBuilder let content: () -> Content
  var body: some View {
    if staticRender {
      VStack(spacing: 0) { content() }.frame(maxHeight: .infinity, alignment: .top)
    } else {
      ScrollView { content() }.scrollIndicators(.hidden)
    }
  }
}

@MainActor
enum AlignmentProbe {
  static var frames: [String: CGRect] = [:]
  static var live = false
}

private struct AlignmentProbeModifier: ViewModifier {
  let id: String
  @Environment(\.trayStaticRender) private var staticRender
  func body(content: Content) -> some View {
    if staticRender || AlignmentProbe.live {
      content.background(GeometryReader { geometry in
        Color.clear
          .onAppear { AlignmentProbe.frames[id] = geometry.frame(in: .global) }
          .onChange(of: geometry.frame(in: .global)) { _, frame in AlignmentProbe.frames[id] = frame }
      })
    } else {
      content
    }
  }
}

extension View {
  func alignmentProbe(_ id: String) -> some View { modifier(AlignmentProbeModifier(id: id)) }
}
