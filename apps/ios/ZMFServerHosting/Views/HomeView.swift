import SwiftUI

struct HomeView: View {
    @Environment(Store.self) private var store
    @Binding var tab: AppTab
    @State private var creating = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    LinkBanner()
                    if let s = store.status {
                        computer(s)
                        if s.servers.isEmpty { empty } else {
                            VStack(spacing: 16) { ForEach(store.servers) { s in NavigationLink(value: s.id) { ServerCard(server: s) }.buttonStyle(.plain) } }
                        }
                        activity
                    } else if store.link == .connecting {
                        ProgressView("Connecting…").frame(maxWidth: .infinity).padding(.top, 120)
                    }
                }
                .padding()
            }
            .navigationTitle(store.status?.engineName ?? "Home")
            .toolbar {
                if store.role >= .admin, store.status != nil { Button("New Server", systemImage: "plus") { creating = true } }
            }
            .navigationDestination(for: String.self) { ServerView(id: $0) }
            .refreshable { try? await store.reload() }
            .sheet(isPresented: $creating) { CreateServerView() }
        }
    }

    private func computer(_ s: EngineStatus) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(s.active) of \(s.maxActive) servers online").font(.headline)
                Spacer()
                Text(s.players == 1 ? "1 player" : "\(s.players) players").foregroundStyle(.secondary).monospacedDigit()
            }
            HStack(spacing: 20) {
                Gauge(title: "Processor", value: "\(Int(s.host.cpuPercent)) %", fraction: s.host.cpuPercent / 100)
                Gauge(title: "Memory", value: "\(megabytes(s.host.ramUsedMb))", fraction: Double(s.host.ramUsedMb) / Double(max(s.host.ramTotalMb, 1)))
                Gauge(title: "Disk free", value: s.host.diskTotalMb > 0 ? megabytes(s.host.diskFreeMb) : "Unavailable", fraction: s.host.diskTotalMb > 0 ? 1 - Double(s.host.diskFreeMb) / Double(s.host.diskTotalMb) : nil)
            }
        }
        .padding()
        .background(Color(.secondarySystemBackground), in: .rect(cornerRadius: 20))
    }
    private var empty: some View {
        ContentUnavailableView {
            Label("No servers yet", systemImage: "cube.transparent")
        } description: { Text("Create your first world. The engine downloads everything it needs.") } actions: {
            if store.role >= .admin { Button("Create Server") { creating = true }.buttonStyle(.glassProminent) }
        }
    }
    @ViewBuilder private var activity: some View {
        if !store.events.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("Recent activity").font(.headline)
                    Spacer()
                    NavigationLink("Show All") { EventsView() }.font(.subheadline)
                }
                ForEach(store.events.prefix(5)) { EventRow(event: $0).padding(.vertical, 6) }
            }
        }
    }
}

/// Shown only while there is no live connection, so stale numbers are never taken for current ones.
struct LinkBanner: View {
    @Environment(Store.self) private var store
    var body: some View {
        if case .offline(let why) = store.link {
            VStack(alignment: .leading, spacing: 8) {
                Label("Not connected", systemImage: "wifi.exclamationmark").font(.headline)
                Text(why).font(.subheadline)
                if store.status != nil { Text("The information below may be out of date. Servers keep running without this app.").font(.footnote).foregroundStyle(.secondary) }
                Button("Try Now") { store.retry() }.buttonStyle(.bordered)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
            .background(.orange.opacity(0.15), in: .rect(cornerRadius: 20))
        }
    }
}

struct EventRow: View {
    @Environment(Store.self) private var store
    var event: EngineEvent
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Image(systemName: event.symbol).foregroundStyle(event.urgent ? .red : .secondary).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(event.title)
                if !event.body.isEmpty { Text(event.body).font(.footnote).foregroundStyle(.secondary) }
            }
            Spacer(minLength: 8)
            Text(event.date, format: .relative(presentation: .numeric, unitsStyle: .narrow)).font(.caption).foregroundStyle(.secondary)
        }
    }
}
struct EventsView: View {
    @Environment(Store.self) private var store
    var body: some View {
        List(store.events) { EventRow(event: $0) }
            .overlay { if store.events.isEmpty { ContentUnavailableView("Nothing yet", systemImage: "bell", description: Text("Joins, crashes, backups and alerts appear here.")) } }
            .navigationTitle("Activity")
    }
}

struct ServerCard: View {
    var server: Server
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            WorldBanner(id: server.id).frame(height: 116)
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text(server.config.name).font(.title3.weight(.semibold)).lineLimit(1)
                    Spacer()
                    StateLabel(state: server.state)
                }
                HStack(spacing: 6) {
                    Text("\(server.config.software.title) \(server.config.mcVersion)")
                    if let m = server.metrics, server.state == .running {
                        Text("·")
                        if let t = m.tps { Text("\(t, format: .number.precision(.fractionLength(1))) TPS") }
                        if let r = m.rssMb { Text(megabytes(r)) }
                    }
                    Spacer()
                    HStack(spacing: -8) { ForEach(server.players.prefix(4)) { HeadView(uuid: $0.uuid, size: 24) } }
                    if server.players.count > 4 { Text("+\(server.players.count - 4)") }
                }
                .font(.subheadline).foregroundStyle(.secondary).monospacedDigit()
                if let p = server.progress { InstallProgress(progress: p) }
                if let e = server.error, !server.state.active { Text(e).font(.footnote).foregroundStyle(.red).lineLimit(3) }
            }
            .padding()
        }
        .background(Color(.secondarySystemBackground))
        .clipShape(.rect(cornerRadius: 20))
        .contentShape(.rect)
    }
}
struct InstallProgress: View {
    var progress: Progress
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let f = progress.fraction { ProgressView(value: min(max(f, 0), 1)) } else { ProgressView().progressViewStyle(.linear) }
            Text(progress.message).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
        }
    }
}

struct ServersView: View {
    @Environment(Store.self) private var store
    @State private var creating = false
    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    LinkBanner()
                    ForEach(store.servers) { s in NavigationLink(value: s.id) { ServerCard(server: s) }.buttonStyle(.plain) }
                    if !store.archived.isEmpty {
                        Text("Archived").font(.headline).padding(.top)
                        ForEach(store.archived) { s in NavigationLink(value: s.id) { HStack { Text(s.config.name); Spacer(); Text("\(s.config.software.title) \(s.config.mcVersion)").foregroundStyle(.secondary) }.padding().background(Color(.secondarySystemBackground), in: .rect(cornerRadius: 16)) }.buttonStyle(.plain) }
                    }
                    NavigationLink { ExternalServersView() } label: { Label("Servers hosted elsewhere", systemImage: "network").frame(maxWidth: .infinity) }.buttonStyle(.bordered).controlSize(.large)
                }
                .padding()
            }
            .navigationTitle("Servers")
            .toolbar { if store.role >= .admin { Button("New Server", systemImage: "plus") { creating = true } } }
            .navigationDestination(for: String.self) { ServerView(id: $0) }
            .refreshable { try? await store.reload() }
            .sheet(isPresented: $creating) { CreateServerView() }
        }
    }
}
