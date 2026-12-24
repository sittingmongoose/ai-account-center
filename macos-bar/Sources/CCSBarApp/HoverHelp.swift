import SwiftUI
import AppKit

@MainActor
enum HoverProbe {
  static var pointer: NSPoint?
  static var location: NSPoint { pointer ?? NSEvent.mouseLocation }
}

@MainActor
final class HoverGate: ObservableObject {
  @Published private(set) var suppressed: Bool
  private let presenters = NSHashTable<HelpPresenter>.weakObjects()

  init(suppressed: Bool = false) { self.suppressed = suppressed }

  func set(_ value: Bool) {
    guard value != suppressed else { return }
    suppressed = value
    for presenter in presenters.allObjects { presenter.gateChanged() }
  }

  func register(_ presenter: HelpPresenter) { presenters.add(presenter) }
}

private struct HoverGatesKey: EnvironmentKey { static let defaultValue: [HoverGate] = [] }
private struct HoverSuppressedKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
  var trayHoverGates: [HoverGate] {
    get { self[HoverGatesKey.self] }
    set { self[HoverGatesKey.self] = newValue }
  }
  var trayHoverSuppressed: Bool {
    get { self[HoverSuppressedKey.self] }
    set { self[HoverSuppressedKey.self] = newValue }
  }
}

private struct TrayHoverLayer: ViewModifier {
  @ObservedObject var gate: HoverGate
  func body(content: Content) -> some View {
    let gate = self.gate
    let suppressed = gate.suppressed
    return content
      .transformEnvironment(\.trayHoverGates) { $0.append(gate) }
      .transformEnvironment(\.trayHoverSuppressed) { $0 = $0 || suppressed }
  }
}

@MainActor
enum HelpProbe {
  static var live = false
  static var texts: [String] = []
}

private struct TrayNativeHelp: ViewModifier {
  let text: String
  @Environment(\.trayHoverSuppressed) private var suppressed
  func body(content: Content) -> some View {
    let shown = suppressed ? "" : text
    if HelpProbe.live { HelpProbe.texts.append(shown) }
    return content.help(shown)
  }
}

extension View {
  func trayHoverLayer(_ gate: HoverGate) -> some View { modifier(TrayHoverLayer(gate: gate)) }
  func trayHelp(_ text: String) -> some View { modifier(TrayNativeHelp(text: text)) }
}

@MainActor
protocol HoverTagOwner: AnyObject {
  func hoverSuppressed()
  func hoverResumed()
}

@MainActor
enum HoverStack {
  private static let members = NSHashTable<NSView>.weakObjects()

  static func register(_ view: NSView) { members.add(view) }

  static func visibleBounds(_ view: NSView) -> NSRect {
    var rect = view.bounds
    var ancestor = view.superview
    while let current = ancestor, !rect.isEmpty {
      if current.clipsToBounds || current is NSClipView || current.superview == nil {
        rect = rect.intersection(view.convert(current.bounds, from: current))
      }
      ancestor = current.superview
    }
    return rect
  }

  static func holds(_ view: NSView, _ windowPoint: NSPoint) -> Bool {
    let point = view.convert(windowPoint, from: nil)
    return view.bounds.contains(point) && visibleBounds(view).contains(point)
  }

  static func drawn(_ view: NSView) -> Bool {
    var current: NSView? = view
    while let next = current {
      if next.isHidden || next.alphaValue < 0.05 || (next.layer?.opacity ?? 1) < 0.05 { return false }
      current = next.superview
    }
    return true
  }

  static func isInFront(_ front: NSView, of back: NSView) -> Bool {
    func chain(_ view: NSView) -> [NSView] {
      var views: [NSView] = []
      var current: NSView? = view
      while let next = current { views.append(next); current = next.superview }
      return views.reversed()
    }
    let a = chain(front), b = chain(back)
    guard let root = a.first, root === b.first else { return false }
    var depth = 0
    while depth < a.count, depth < b.count, a[depth] === b[depth] { depth += 1 }
    if depth == a.count { return false }
    if depth == b.count { return true }
    let siblings = a[depth - 1].subviews
    let frontIndex = siblings.firstIndex { $0 === a[depth] } ?? 0
    let backIndex = siblings.firstIndex { $0 === b[depth] } ?? 0
    return frontIndex > backIndex
  }

  static func covered(_ view: NSView, at windowPoint: NSPoint) -> Bool {
    guard let window = view.window else { return false }
    return members.allObjects.contains { other in
      guard other !== view, other.window === window, !(other is DetailsRowButton), holds(other, windowPoint) else { return false }
      if let help = other as? HoverHelpView, help.presenter.suppressed { return false }
      return drawn(other) && isInFront(other, of: view)
    }
  }

  static func nestedControl(at windowPoint: NSPoint, in window: NSWindow, except view: NSView) -> Bool {
    members.allObjects.contains { other in
      guard other !== view, other.window === window, !(other is DetailsRowButton) else { return false }
      if let help = other as? HoverHelpView, help.presenter.suppressed { return false }
      return !other.isHiddenOrHasHiddenAncestor && holds(other, windowPoint)
    }
  }

  static func observeScroll(_ view: NSView, _ observed: inout NSClipView?, _ selector: Selector) {
    let clip = view.window == nil ? nil : view.enclosingScrollView?.contentView
    guard clip !== observed else { return }
    if let observed { NotificationCenter.default.removeObserver(view, name: NSView.boundsDidChangeNotification, object: observed) }
    observed = clip
    if let clip { NotificationCenter.default.addObserver(view, selector: selector, name: NSView.boundsDidChangeNotification, object: clip) }
  }
}

@MainActor
final class HelpPresenter {
  private weak var owner: NSView?
  private var pending: DispatchWorkItem?
  private var resume: DispatchWorkItem?
  private var panel: NSPanel?
  private var label: NSTextField?
  private var clickMonitor: Any?
  private var dismissed = false
  var text = "" {
    didSet {
      guard text != oldValue, panel != nil else { return }
      if canPresent { layout() } else { hide() }
    }
  }
  var gates: [HoverGate] = [] {
    didSet { for gate in gates { gate.register(self) } }
  }

  init(owner: NSView) { self.owner = owner }

  var suppressed: Bool { gates.contains { $0.suppressed } }

  func gateChanged() {
    if suppressed {
      resume?.cancel()
      resume = nil
      hide()
      (owner as? HoverTagOwner)?.hoverSuppressed()
    } else {
      resumeSoon()
    }
  }

  func resumeSoon() {
    resume?.cancel()
    let work = DispatchWorkItem { [weak self] in
      self?.resume = nil
      (self?.owner as? HoverTagOwner)?.hoverResumed()
    }
    resume = work
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.4, execute: work)
  }

  func schedule() {
    hide()
    let work = DispatchWorkItem { [weak self] in self?.show() }
    pending = work
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.35, execute: work)
  }

  var isActive: Bool { pending != nil || panel != nil }

  func pointerInside() -> Bool {
    guard let owner, let window = owner.window else { return false }
    return HoverStack.holds(owner, window.convertPoint(fromScreen: HoverProbe.location))
  }

  var pointerOnOwner: Bool {
    guard pointerInside(), let owner, let window = owner.window else { return false }
    return !HoverStack.covered(owner, at: window.convertPoint(fromScreen: HoverProbe.location))
  }

  private var ownerVisible: Bool {
    guard let owner, let window = owner.window, window.isVisible, window.alphaValue > 0.05 else { return false }
    return HoverStack.drawn(owner)
  }

  private func coveredByAnotherWindow(_ window: NSWindow) -> Bool {
    guard HoverProbe.pointer == nil else { return false }
    let number = NSWindow.windowNumber(at: NSEvent.mouseLocation, belowWindowWithWindowNumber: 0)
    guard number != 0, number != window.windowNumber,
      let top = NSApplication.shared.windows.first(where: { $0.windowNumber == number }) else { return false }
    return top.isVisible && top.identifier?.rawValue != "account-center-hover-help"
  }

  var canPresent: Bool {
    guard let owner, let window = owner.window, !text.isEmpty, !suppressed, pointerOnOwner, ownerVisible else { return false }
    return !coveredByAnotherWindow(window)
  }

  func follow(blocked: Bool = false) {
    guard !blocked, !suppressed, pointerOnOwner else { pointerLeft(); return }
    if !isActive && !dismissed && canPresent { schedule() }
  }

  func pointerLeft() {
    hide()
    dismissed = false
  }

  func dismissForClick() {
    hide()
    dismissed = true
  }

  func show() {
    pending = nil
    guard canPresent, let window = owner?.window else { return }
    let label = NSTextField(wrappingLabelWithString: text)
    label.font = .systemFont(ofSize: 12)
    label.textColor = .labelColor
    label.setAccessibilityIdentifier("account-center-tooltip-text")
    let glass = NSGlassEffectView(frame: NSRect(x: 0, y: 0, width: 110, height: 28))
    glass.style = .regular
    glass.cornerRadius = 10
    let content = NSView(frame: glass.bounds)
    content.autoresizingMask = [.width, .height]
    content.addSubview(label)
    glass.contentView = content
    let help = NSPanel(contentRect: glass.bounds, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    help.title = "AI Account Center help"
    help.identifier = NSUserInterfaceItemIdentifier("account-center-hover-help")
    help.contentView = glass
    help.isOpaque = false
    help.backgroundColor = .clear
    help.hasShadow = true
    help.hidesOnDeactivate = false
    help.ignoresMouseEvents = true
    help.appearance = window.effectiveAppearance
    help.level = NSWindow.Level(rawValue: window.level.rawValue + 1)
    help.collectionBehavior = [.transient, .fullScreenAuxiliary]
    panel = help
    self.label = label
    layout()
    window.addChildWindow(help, ordered: .above)
    help.orderFrontRegardless()
    clickMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .keyDown]) { [weak self] event in
      self?.dismissForClick()
      return event
    }
  }

  private func layout() {
    guard let help = panel, let label, let owner, let window = owner.window else { return }
    label.stringValue = text
    label.setAccessibilityLabel(text)
    let measure = NSTextField(wrappingLabelWithString: text)
    measure.font = label.font
    let width = min(340, max(110, measure.intrinsicContentSize.width + 22))
    let textHeight = measure.cell?.cellSize(forBounds: NSRect(x: 0, y: 0, width: width - 22, height: 200)).height ?? 15
    let height = max(28, textHeight + 14)
    label.frame = NSRect(x: 11, y: 7, width: width - 22, height: height - 14)
    let rect = window.convertToScreen(owner.convert(owner.bounds, to: nil))
    let screen = window.screen?.visibleFrame ?? NSScreen.main?.visibleFrame ?? rect
    let x = min(max(screen.minX + 4, rect.midX - width / 2), screen.maxX - width - 4)
    let below = rect.minY - height - 6
    help.setFrame(NSRect(x: x, y: below >= screen.minY + 4 ? below : rect.maxY + 6, width: width, height: height), display: true)
  }

  var isShowing: Bool { panel != nil }

  func flushPending() {
    guard let work = pending else { return }
    work.perform()
    work.cancel()
  }

  func hide() {
    pending?.cancel()
    pending = nil
    if let clickMonitor { NSEvent.removeMonitor(clickMonitor) }
    clickMonitor = nil
    if let panel {
      panel.parent?.removeChildWindow(panel)
      panel.orderOut(nil)
    }
    panel = nil
    label = nil
  }
}

struct HoverHelp: NSViewRepresentable {
  let text: String
  var identifier = ""
  var action: (() -> Void)? = nil

  func makeNSView(context: Context) -> HoverHelpView { HoverHelpView() }
  func updateNSView(_ view: HoverHelpView, context: Context) {
    view.presenter.text = text
    view.presenter.gates = context.environment.trayHoverGates
    if view.presenter.suppressed { view.presenter.hide() }
    view.action = action
    view.identifier = NSUserInterfaceItemIdentifier(identifier)
    view.setAccessibilityLabel(text)
    view.setAccessibilityHelp(text)
  }
}

final class HoverHelpView: NSView, HoverTagOwner {
  lazy var presenter = HelpPresenter(owner: self)
  var action: (() -> Void)?
  private var area: NSTrackingArea?
  private weak var scrollClip: NSClipView?

  override func hitTest(_ point: NSPoint) -> NSView? { nil }

  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    HoverStack.register(self)
    HoverStack.observeScroll(self, &scrollClip, #selector(contentScrolled))
    if window != nil { presenter.resumeSoon() }
  }
  override func viewDidMoveToSuperview() {
    super.viewDidMoveToSuperview()
    HoverStack.observeScroll(self, &scrollClip, #selector(contentScrolled))
  }
  @objc private func contentScrolled(_ note: Notification) { presenter.follow() }

  override func updateTrackingAreas() {
    if let area { removeTrackingArea(area) }
    let next = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect], owner: self)
    addTrackingArea(next)
    area = next
    super.updateTrackingAreas()
  }
  override func mouseEntered(with event: NSEvent) { presenter.follow() }
  override func mouseMoved(with event: NSEvent) { presenter.follow() }
  override func mouseExited(with event: NSEvent) { presenter.pointerLeft() }
  override func viewWillMove(toWindow newWindow: NSWindow?) {
    presenter.hide()
    super.viewWillMove(toWindow: newWindow)
  }
  func hoverSuppressed() {}
  func hoverResumed() { presenter.follow() }
  func performAction() { action?() }
}

extension View {
  func hoverHelp(_ text: String, id: String = "", action: (() -> Void)? = nil) -> some View {
    overlay(HoverHelp(text: text, identifier: id, action: action))
  }
}

struct DetailsRowTarget: NSViewRepresentable {
  let tooltip: String
  let identifier: String
  var onHover: (Bool) -> Void = { _ in }
  let action: () -> Void

  func makeCoordinator() -> Coordinator { Coordinator() }
  func makeNSView(context: Context) -> DetailsRowButton {
    let button = DetailsRowButton()
    button.isBordered = false
    button.title = ""
    button.bezelStyle = .regularSquare
    button.imagePosition = .noImage
    button.focusRingType = .none
    button.target = context.coordinator
    button.action = #selector(Coordinator.pressed(_:))
    updateNSView(button, context: context)
    return button
  }
  func updateNSView(_ button: DetailsRowButton, context: Context) {
    context.coordinator.action = action
    button.onHover = onHover
    button.presenter.text = tooltip
    button.presenter.gates = context.environment.trayHoverGates
    if button.presenter.suppressed { button.hoverSuppressed() }
    button.identifier = NSUserInterfaceItemIdentifier(identifier)
    button.setAccessibilityLabel(tooltip)
    button.setAccessibilityHelp(tooltip)
    button.toolTip = nil
  }
  final class Coordinator: NSObject {
    var action: () -> Void = {}
    @objc func pressed(_ sender: NSButton) { action() }
  }
}

final class DetailsRowButton: NSButton, HoverTagOwner {
  lazy var presenter = HelpPresenter(owner: self)
  var onHover: (Bool) -> Void = { _ in }
  private var area: NSTrackingArea?
  private(set) var hovering = false
  private weak var scrollClip: NSClipView?

  override func draw(_ dirtyRect: NSRect) {}

  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    HoverStack.register(self)
    HoverStack.observeScroll(self, &scrollClip, #selector(contentScrolled))
    if window != nil { presenter.resumeSoon() }
  }
  override func viewDidMoveToSuperview() {
    super.viewDidMoveToSuperview()
    HoverStack.observeScroll(self, &scrollClip, #selector(contentScrolled))
  }
  @objc private func contentScrolled(_ note: Notification) { follow() }

  override func updateTrackingAreas() {
    if let area { removeTrackingArea(area) }
    let next = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect], owner: self)
    addTrackingArea(next)
    area = next
    super.updateTrackingAreas()
  }
  private func setHovering(_ value: Bool) {
    guard value != hovering else { return }
    hovering = value
    onHover(value)
  }
  private func follow() {
    let inside = !presenter.suppressed && presenter.pointerOnOwner
    setHovering(inside)
    presenter.follow(blocked: !inside || overNestedControl)
  }
  override func mouseEntered(with event: NSEvent) { follow() }
  override func mouseMoved(with event: NSEvent) { follow() }
  override func mouseExited(with event: NSEvent) { setHovering(false); presenter.pointerLeft() }
  override func mouseDown(with event: NSEvent) { presenter.dismissForClick(); super.mouseDown(with: event) }
  override func viewWillMove(toWindow newWindow: NSWindow?) {
    presenter.hide()
    super.viewWillMove(toWindow: newWindow)
  }
  func hoverSuppressed() {
    presenter.hide()
    setHovering(false)
  }
  func hoverResumed() { follow() }

  private var overNestedControl: Bool {
    guard let window else { return false }
    return nestedControl(at: window.convertPoint(fromScreen: HoverProbe.location))
  }

  func nestedControl(at windowPoint: NSPoint) -> Bool {
    guard let window else { return false }
    return HoverStack.nestedControl(at: windowPoint, in: window, except: self)
  }

  override func hitTest(_ point: NSPoint) -> NSView? {
    if presenter.suppressed { return nil }
    guard let superview else { return super.hitTest(point) }
    let windowPoint = superview.convert(point, to: nil)
    return nestedControl(at: windowPoint) ? nil : super.hitTest(point)
  }
}

struct RowActionExclusion: NSViewRepresentable {
  func makeNSView(context: Context) -> RowActionExclusionView { RowActionExclusionView() }
  func updateNSView(_ view: RowActionExclusionView, context: Context) {}
}

final class RowActionExclusionView: NSView {
  override func hitTest(_ point: NSPoint) -> NSView? { nil }
  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    HoverStack.register(self)
  }
}
