import BackgroundTasks
import SwiftUI

let alertTask = "com.zmftechnologies.serverhosting.alerts"

@main struct ZMFServerHostingApp: App {
    @State private var store = Store()
    @Environment(\.scenePhase) private var phase
    @AppStorage("appearance") private var appearance = "dark"

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(store)
                .tint(Color.brand)
                .preferredColorScheme(appearance == "system" ? nil : appearance == "light" ? .light : .dark)
        }
        .onChange(of: phase, initial: true) { _, p in
            switch p {
            case .active: store.start()
            case .background:
                // Servers run on the hosting computer, so nothing here has to stay alive.
                store.stop()
                let r = BGAppRefreshTaskRequest(identifier: alertTask)
                r.earliestBeginDate = .now + 15 * 60
                try? BGTaskScheduler.shared.submit(r)
            default: break
            }
        }
        .backgroundTask(.appRefresh(alertTask)) { await Store.fetchAlerts() }
    }
}

extension Color {
    /// The app's green: readable on black, and still dark enough for white button text.
    nonisolated static let brand = Color(uiColor: UIColor { @Sendable t in t.userInterfaceStyle == .dark
        ? UIColor(red: 0x35 / 255.0, green: 0x99 / 255.0, blue: 0x4F / 255.0, alpha: 1)
        : UIColor(red: 0x2E / 255.0, green: 0x7D / 255.0, blue: 0x46 / 255.0, alpha: 1) })
}

enum AppTab: String { case home, servers, map, players, more }

struct RootView: View {
    @Environment(Store.self) private var store
    @State private var tab = AppTab(rawValue: UserDefaults.standard.string(forKey: "openTab") ?? "") ?? .home
    @State private var offered: PairLink?

    var body: some View {
        Group {
            if store.api == nil {
                WelcomeView(offered: $offered)
            } else {
                TabView(selection: $tab) {
                    Tab("Home", systemImage: "square.grid.2x2.fill", value: .home) { HomeView(tab: $tab) }
                    Tab("Servers", systemImage: "server.rack", value: .servers) { ServersView() }
                    Tab("Live Map", systemImage: "map.fill", value: .map) { MapTab() }
                    Tab("Players", systemImage: "person.2.fill", value: .players) { PlayersTab() }
                    Tab("More", systemImage: "ellipsis", value: .more) { MoreView() }
                }
                .tabBarMinimizeBehavior(.onScrollDown)
            }
        }
        .onOpenURL { if let l = PairLink($0.absoluteString), store.api == nil { offered = l } }
        .overlay(alignment: .top) { Toast() }
        #if DEBUG
        .task {
            // Automated UI checks pair through a launch argument instead of the camera.
            if let s = UserDefaults.standard.string(forKey: "pairURL"), store.api == nil, let l = PairLink(s) { try? await store.pair(l) }
        }
        #endif
    }
}

/// Messages from the engine, in its own words.
struct Toast: View {
    @Environment(Store.self) private var store
    var body: some View {
        if let t = store.toast {
            Text(t)
                .font(.subheadline)
                .padding(.horizontal, 16).padding(.vertical, 12)
                .glassEffect(.regular, in: .rect(cornerRadius: 18))
                .padding(.horizontal)
                .onTapGesture { store.toast = nil }
                .transition(.move(edge: .top).combined(with: .opacity))
                .task(id: t) {
                    try? await Task.sleep(for: .seconds(6))
                    if !Task.isCancelled { withAnimation { store.toast = nil } }
                }
                .accessibilityAddTraits(.isStaticText)
        }
    }
}
