import SwiftUI
import WebKit

@main
struct AccountCenterApp: App {
    var body: some Scene {
        WindowGroup {
            ConnectionView()
        }
    }
}

private struct ConnectionView: View {
    @AppStorage("dashboardOrigin") private var address = ""
    @AppStorage("dashboardCamera") private var camera = ""
    @State private var editing = false

    private var saved: DashboardOrigin? { try? DashboardOrigin(address) }

    var body: some View {
        Group {
            if !editing, let origin = saved {
                DashboardView(origin: origin, cameraAllowed: Binding {
                    camera == origin.address
                } set: {
                    camera = $0 ? origin.address : ""
                }) {
                    editing = true
                }
                .id(origin.address)
            } else {
                ServerSetup(address: address) {
                    save($0.address)
                    editing = false
                } forget: {
                    save("")
                }
            }
        }
        .task(id: address) { await DashboardData.keepOnly(saved) }
    }

    private func save(_ next: String) {
        if next != address { camera = "" }
        address = next
    }
}

private struct ServerSetup: View {
    @State private var input: String
    @State private var problem: String?
    @FocusState private var focused: Bool
    let address: String
    let connect: (DashboardOrigin) -> Void
    let forget: () -> Void

    init(address: String, connect: @escaping (DashboardOrigin) -> Void, forget: @escaping () -> Void) {
        self.address = address
        self.connect = connect
        self.forget = forget
        _input = State(initialValue: address)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) {
                HStack(spacing: 14) {
                    Image("Mark")
                        .resizable()
                        .frame(width: 56, height: 56)
                        .clipShape(.rect(cornerRadius: 14))
                        .overlay(RoundedRectangle(cornerRadius: 14).stroke(.white.opacity(0.15)))
                        .accessibilityHidden(true)
                    Text("AI Account Center")
                        .font(.title3.weight(.semibold))
                }
                VStack(alignment: .leading, spacing: 10) {
                    Text("Connect to your dashboard")
                        .font(.largeTitle.bold())
                    Text("Enter the address you use to open AI Account Center. Only connect to a server you trust.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                VStack(alignment: .leading, spacing: 12) {
                    Text("Dashboard address").font(.subheadline.weight(.semibold))
                    HStack {
                        Image(systemName: "link").foregroundStyle(.cyan)
                        TextField("https://aac.example.com", text: $input)
                            .accessibilityLabel("Dashboard address")
                            .focused($focused)
                            .keyboardType(.URL)
                            .textContentType(.URL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .submitLabel(.go)
                            .onSubmit(open)
                            .onChange(of: input) { problem = nil }
                        if !input.isEmpty {
                            Button("Clear address", systemImage: "xmark.circle.fill") {
                                input = ""
                                focused = true
                            }
                            .labelStyle(.iconOnly)
                            .foregroundStyle(.secondary)
                        }
                    }
                    .padding(16)
                    .background(.black.opacity(0.23), in: .rect(cornerRadius: 16))
                    .overlay(RoundedRectangle(cornerRadius: 16).stroke(focused ? Color.cyan : .white.opacity(0.25)))
                    if let problem {
                        Text(problem).font(.callout).foregroundStyle(.orange)
                    }
                    Button(action: open) {
                        Label("Connect", systemImage: "arrow.right")
                            .labelStyle(.titleAndIcon)
                            .font(.headline)
                            .frame(maxWidth: .infinity, minHeight: 40)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Color(red: 0.17, green: 0.34, blue: 0.91))
                    if !address.isEmpty {
                        Button("Forget saved address", role: .destructive) {
                            input = ""
                            forget()
                        }
                        .frame(maxWidth: .infinity, minHeight: 40)
                    }
                }
                Divider()
                Label {
                    Text("This device keeps the address, your sign-in for as long as the dashboard allows, and your camera choice. Forget the saved address to delete all three.")
                        .fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: "lock.shield").foregroundStyle(.cyan)
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                #if DEBUG && targetEnvironment(simulator)
                Text("Simulator testing also accepts HTTP on localhost or 127.0.0.1.")
                    .foregroundStyle(.secondary).font(.footnote)
                #endif
            }
            .frame(maxWidth: 460)
            .padding(.horizontal, 26)
            .padding(.vertical, 40)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background {
            LinearGradient(colors: [
                Color(red: 0.09, green: 0.17, blue: 0.29),
                Color(red: 0.05, green: 0.07, blue: 0.10)
            ], startPoint: .topLeading, endPoint: .bottomTrailing)
            .ignoresSafeArea()
        }
        .environment(\.colorScheme, .dark)
        .toolbarColorScheme(.dark, for: .statusBar)
    }

    private func open() {
        do {
            let origin = try DashboardOrigin(input)
            focused = false
            connect(origin)
        } catch {
            problem = error.localizedDescription
        }
    }
}

private struct DashboardView: View {
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var dashboard: Dashboard
    @State private var collapsed = false

    init(origin: DashboardOrigin, opened: DashboardWindow? = nil, cameraAllowed: Binding<Bool>, whenLeft: @escaping () -> Void) {
        _dashboard = StateObject(wrappedValue: Dashboard(origin: origin, opened: opened, cameraAllowed: cameraAllowed, whenLeft: whenLeft))
    }

    private var isWindow: Bool { dashboard.opened != nil }
    private var wayOut: String { isWindow ? "Close" : "Change address" }
    private var showsBar: Bool { (isWindow || dashboard.layout == .aboveBar) && !dashboard.sceneCovers }
    private var pageHoldsTheClock: Bool { !isWindow && dashboard.layout == .wholeGlass && dashboard.failure == nil }

    var body: some View {
        VStack(spacing: 0) {
            DashboardBrowser(dashboard: dashboard)
                .ignoresSafeArea(edges: showsBar ? [] : .all)
                .overlay {
                    if let failure = dashboard.failure {
                        ContentUnavailableView {
                            Label("Dashboard unavailable", systemImage: "network.slash")
                        } description: {
                            Text(failure)
                        } actions: {
                            Button("Try again", action: dashboard.reload).buttonStyle(.borderedProminent)
                            Button(wayOut, action: dashboard.leave)
                        }
                        .background(.background)
                    } else if dashboard.loading {
                        VStack(spacing: 18) {
                            ProgressView("Connecting…")
                            Button(wayOut, action: dashboard.leave)
                                .buttonStyle(.bordered)
                        }
                        .padding(24)
                        .background(.regularMaterial, in: .rect(cornerRadius: 18))
                    }
                }
                .overlay(alignment: .bottom) {
                    if dashboard.cameraOn, !dashboard.sceneCovers, !showsBar {
                        Button(action: dashboard.stopCamera) {
                            Label("Stop camera", systemImage: "video.slash.fill")
                                .padding(.horizontal, 18)
                                .frame(minHeight: 44)
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(.red)
                        .background(.regularMaterial, in: .capsule)
                    }
                }
            if showsBar {
                Divider()
                bar
            }
        }
        .toolbarColorScheme(pageHoldsTheClock ? .dark : nil, for: .statusBar)
        .statusBarHidden(dashboard.sceneCovers)
        .onChange(of: scenePhase, initial: true) { dashboard.phaseChanged(scenePhase) }
        .task { await dashboard.followNetwork() }
        .onDisappear { dashboard.shutdown() }
        .fullScreenCover(item: $dashboard.window) { window in
            DashboardView(origin: dashboard.origin, opened: window, cameraAllowed: .constant(false)) { dashboard.window = nil }
        }
        .alert(item: $dashboard.prompt) { prompt in
            switch prompt {
            case .camera(let request):
                return Alert(
                    title: Text("Use the front camera?"),
                    message: Text("While you track, \(dashboard.origin.address) receives relative head movement and, if you enable hand gestures, gesture commands, pointer positions and the distance between your hands in the image. Camera images, eye positions, face geometry and full hand data stay on this device and are never saved. Stop tracking at any time. This question comes once for each saved address."),
                    primaryButton: .default(Text("Allow")) { dashboard.allow(request) },
                    secondaryButton: .cancel { dashboard.cancel(request) }
                )
            case .external(let url):
                return Alert(
                    title: Text("Open in browser?"),
                    message: Text(verbatim: url.host ?? ""),
                    primaryButton: .default(Text("Open")) { UIApplication.shared.open(url) },
                    secondaryButton: .cancel()
                )
            case .notice(let message):
                return Alert(title: Text("AI Account Center"), message: Text(verbatim: message),
                             dismissButton: .default(Text("OK")) { dashboard.finishNotice() })
            }
        }
    }

    private var bar: some View {
        HStack(spacing: 4) {
            if collapsed {
                Button {
                    collapsed = false
                } label: {
                    Label("Show controls", systemImage: "chevron.up")
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .contentShape(Rectangle())
                }
            } else {
                control(wayOut, icon: isWindow ? "xmark" : "slider.horizontal.3", action: dashboard.leave)
                Text(dashboard.origin.address)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                control("Reload", icon: "arrow.clockwise", action: dashboard.reload)
                control("Hide controls", icon: "chevron.down") { collapsed = true }
            }
            if dashboard.cameraOn {
                control("Stop camera", icon: "video.slash.fill", action: dashboard.stopCamera)
                    .foregroundStyle(.red)
            }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.plain)
        .padding(.horizontal, 8)
        .background(.bar)
    }

    private func control(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
    }
}

private struct DashboardBrowser: UIViewRepresentable {
    let dashboard: Dashboard

    func makeUIView(context: Context) -> DashboardSurface {
        dashboard.makeBrowser()
    }

    func updateUIView(_ view: DashboardSurface, context: Context) {}

    static func dismantleUIView(_ surface: DashboardSurface, coordinator: ()) {
        let view = surface.browser
        (view.navigationDelegate as? Dashboard)?.shutdown()
        view.configuration.userContentController.removeAllScriptMessageHandlers()
        view.navigationDelegate = nil
        view.uiDelegate = nil
        view.stopLoading()
    }
}
