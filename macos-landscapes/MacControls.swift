import AppKit
import SwiftUI

@MainActor
final class MacControls: ObservableObject {
    weak var owner: DemoController?
    @Published var index = 0
    @Published var detail = false
    @Published var touring = false
    @Published var tracking = false
    @Published var requesting = false
    @Published var hands = true
    @Published var status = "Opening \(MacLandscapeApp.name)…"
    @Published var rate = ""
    @Published var peak = 0
    @Published var nativeRate = false { didSet { owner?.plan() } }
    @Published var resolution: DisplayPlan.Resolution = .auto { didSet { owner?.resolution = resolution } }
    private let cursor = HandCursor(frame: CGRect(x: 0, y: 0, width: 22, height: 22))
    private lazy var bar = NSHostingView(rootView: ControlBar(state: self))
    private lazy var title = NSHostingView(rootView: ScenePicker(state: self))
    private(set) var frames: MacControlFrames?
    var hidden: Bool { bar.isHidden }
    var visibleFrames: MacControlFrames? { hidden ? nil : frames }

    func install(_ owner: DemoController, in root: NSView) {
        resolution = owner.resolution
        self.owner = owner
        cursor.isHidden = true
        cursor.wantsLayer = true
        cursor.layer?.backgroundColor = NSColor.white.withAlphaComponent(0.35).cgColor
        cursor.layer?.borderColor = NSColor.white.cgColor
        cursor.layer?.borderWidth = 2
        cursor.layer?.cornerRadius = 11
        root.addSubview(cursor)
        bar.sizingOptions = []
        title.sizingOptions = []
        root.addSubview(bar)
        root.addSubview(title)
        layout()
    }

    func layout() {
        guard let view = owner?.surface else { return }
        if peak != view.panel.maximumFramesPerSecond { peak = view.panel.maximumFramesPerSecond }
        let inset = view.panel.screen.safeAreaInsets
        let layout = MacControlFrames(bounds: view.bounds, top: inset.top, bottom: inset.bottom, soundOpen: owner?.soundOpen == true)
        frames = layout
        bar.frame = layout.bar
        title.frame = layout.title
    }

    func show(_ visible: Bool) {
        bar.isHidden = !visible
        title.isHidden = !visible
        if !visible { NSCursor.setHiddenUntilMouseMoves(true) }
    }

    func aim(_ pointer: [String: Any]?) {
        guard let frame = owner?.surface.shownFrame, let x = pointer?["x"] as? Double, let y = pointer?["y"] as? Double,
              (0...1).contains(x), (0...1).contains(y) else { cursor.isHidden = true; return }
        cursor.setFrameOrigin(CGPoint(x: frame.minX + frame.width * x - 11, y: frame.minY + frame.height * y - 11))
        cursor.isHidden = false
    }
}

private final class HandCursor: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

private let landscapeTint = Color(red: 0.51, green: 0.91, blue: 0.83)

private struct Panel: ViewModifier {
    func body(content: Content) -> some View {
        content
            .foregroundStyle(.white)
            .background(Color(red: 0.04, green: 0.075, blue: 0.12).opacity(0.92), in: .rect(cornerRadius: 18))
            .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(.white.opacity(0.16)))
            .environment(\.colorScheme, .dark)
    }
}

private struct ScenePicker: View {
    @ObservedObject var state: MacControls

    var body: some View {
        Menu {
            ForEach(MacScene.names.indices, id: \.self) { i in
                Button {
                    state.owner?.act(.scene(i))
                } label: {
                    if i == state.index { Label(MacScene.names[i], systemImage: "checkmark") }
                    else { Text(MacScene.names[i]) }
                }
                .keyboardShortcut(KeyEquivalent(Character(String(i + 1))), modifiers: [])
            }
        } label: {
            HStack(spacing: 14) {
                Text(String(format: "%02d / %02d", state.index + 1, MacScene.order.count))
                    .font(.system(size: 12, weight: .bold, design: .rounded).monospacedDigit())
                    .foregroundStyle(landscapeTint)
                VStack(alignment: .leading, spacing: 2) {
                    Text(MacScene.names[state.index]).font(.system(size: 16, weight: .semibold))
                    Text("Sample data").font(.system(size: 11)).foregroundStyle(.white.opacity(0.7))
                }
                Spacer()
                Image(systemName: "chevron.down").font(.caption.bold())
            }
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .menuStyle(.borderlessButton)
        .modifier(Panel())
        .help("Choose a landscape (1–8)")
    }
}

private struct Tool: View {
    let name: String
    let symbol: String
    let shortcut: String
    let selected: Bool
    let compact: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Image(systemName: symbol).font(.system(size: 15, weight: .medium))
                if !compact { Text(name).font(.system(size: 13, weight: .semibold)) }
            }
            .foregroundStyle(selected ? Color.black : .white)
            .frame(minWidth: 22, minHeight: 40)
            .padding(.horizontal, 10)
            .background(selected ? landscapeTint : Color.white.opacity(hovered ? 0.18 : 0.06), in: .rect(cornerRadius: 12))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityValue(selected ? "On" : "")
        .help("\(name) (\(shortcut))")
        .onHover { hovered = $0 }
    }
}

private struct ControlBar: View {
    @ObservedObject var state: MacControls

    private func tool(_ label: String, _ icon: String, _ key: String, _ action: MacAction,
                      _ selected: Bool = false, compact: Bool = false) -> some View {
        Tool(name: label, symbol: icon, shortcut: key, selected: selected, compact: compact) {
            state.owner?.act(action)
        }
    }

    private func tools(compact: Bool) -> some View {
        HStack(spacing: 5) {
            tool("Previous", "chevron.left", "←", .step(-1), compact: true)
            tool("Next", "chevron.right", "→", .step(1), compact: true)
            tool("Replay", "arrow.counterclockwise", "R", .replay, compact: true)
            tool(state.detail ? "Overview" : "Detail", state.detail ? "minus.magnifyingglass" : "plus.magnifyingglass",
                 "Space", .detail, state.detail, compact: compact)
            tool(state.touring ? "Stop tour" : "Tour", state.touring ? "pause.fill" : "play.fill", "T", .tour, state.touring, compact: compact)
            Divider().frame(height: 24).padding(.horizontal, 4)
            tool(state.requesting ? "Cancel" : "Follow", state.requesting ? "hourglass" : "person.crop.rectangle",
                 "F", .camera, state.tracking || state.requesting, compact: compact)
            tool("Hands", "hand.raised", "G", .hands, state.tracking && state.hands, compact: compact)
                .disabled(!state.tracking).opacity(state.tracking ? 1 : 0.45)
            tool("Center", "scope", "C", .center, compact: compact)
            Divider().frame(height: 24).padding(.horizontal, 4)
            tool("Hide controls", "eye.slash", "H or right-click", .controls, compact: true)
            tool("Quit", "xmark", "Esc", .quit, compact: true)
        }
        .fixedSize()
    }

    var body: some View {
        VStack(spacing: 8) {
            ViewThatFits(in: .horizontal) {
                tools(compact: false)
                tools(compact: true)
            }
            HStack(spacing: 12) {
                Text(state.status).lineLimit(1).minimumScaleFactor(0.8)
                if !state.rate.isEmpty {
                    Divider().frame(height: 11)
                    Text(state.rate).monospacedDigit().foregroundStyle(landscapeTint)
                }
                if state.resolution == .native || state.resolution == .auto {
                    Picker("Render resolution", selection: $state.resolution) {
                        Text("Adaptive").tag(DisplayPlan.Resolution.auto)
                        Text("Native").tag(DisplayPlan.Resolution.native)
                    }
                    .pickerStyle(.menu)
                    .controlSize(.small)
                    .labelsHidden()
                    .fixedSize()
                    .help("Adaptive adjusts detail to maintain frame rate. Native draws every pixel.")
                }
                if state.peak > 60 {
                    Picker("Refresh rate", selection: $state.nativeRate) {
                        Text("60 Hz").tag(false)
                        Text("\(state.peak) Hz").tag(true)
                    }
                    .pickerStyle(.menu)
                    .controlSize(.small)
                    .labelsHidden()
                    .fixedSize()
                    .help("Choose the maximum frame rate")
                }
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(.white.opacity(0.85))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .modifier(Panel())
    }
}
