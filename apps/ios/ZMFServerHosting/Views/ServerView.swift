import Charts
import PhotosUI
import SwiftUI

struct ServerView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var id: String
    @State private var confirming: String?

    var body: some View {
        if let s = store.server(id) { content(s) } else { ContentUnavailableView("Server not found", systemImage: "cube.transparent", description: Text("It may have been deleted.")) }
    }

    private func content(_ s: Server) -> some View {
        List {
            Section {
                WorldBanner(id: id).frame(height: 150).listRowInsets(.init())
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        StateLabel(state: s.state)
                        Spacer()
                        Text("\(s.config.software.title) \(s.config.mcVersion)").foregroundStyle(.secondary)
                    }
                    if !s.config.description.isEmpty { Text(s.config.description).foregroundStyle(.secondary) }
                    if let p = s.progress { InstallProgress(progress: p) }
                    if let e = s.error, !s.state.active { Text(e).font(.footnote).foregroundStyle(.red).textSelection(.enabled) }
                    if store.role >= .admin { controls(s) }
                }
                .padding(.vertical, 4)
            }
            if s.state == .running, let m = s.metrics {
                Section {
                    NavigationLink { PerformanceView(id: id) } label: {
                        HStack(spacing: 16) {
                            Gauge(title: "TPS", value: m.tps.map { $0.formatted(.number.precision(.fractionLength(1))) } ?? "Unavailable", fraction: nil)
                            Gauge(title: "Memory", value: m.rssMb.map(megabytes) ?? "Unavailable", fraction: nil)
                            Gauge(title: "Players", value: "\(s.players.count)", fraction: nil)
                            Gauge(title: "Uptime", value: m.uptimeSecs.map(duration) ?? "Unavailable", fraction: nil)
                        }
                    }
                }
            }
            Section {
                NavigationLink { NetworkView(id: id) } label: { Label("Connect", systemImage: "link") }
                NavigationLink { MapScreen(id: id) } label: { Label("Map", systemImage: "map") }
                if store.role >= .moderator {
                    NavigationLink { ConsoleView(id: id) } label: { Label("Console", systemImage: "terminal") }
                    NavigationLink { PlayersView(id: id) } label: { Label("Players", systemImage: "person.2") }
                    NavigationLink { ApplicationsView(id: id) } label: { Label("SMP Applications", systemImage: "person.crop.circle.badge.questionmark") }
                    NavigationLink { BackupsView(id: id) } label: { Label("Backups", systemImage: "externaldrive") }
                }
                if store.role >= .admin {
                    if let c = s.config.software.contentName { NavigationLink { ContentView(id: id) } label: { Label(c, systemImage: "puzzlepiece.extension") } }
                    NavigationLink { FilesView(id: id, path: "") } label: { Label("Files", systemImage: "folder") }
                    NavigationLink { ServerSettingsView(id: id) } label: { Label("Settings", systemImage: "slider.horizontal.3") }
                }
                NavigationLink { PerformanceView(id: id) } label: { Label("Performance", systemImage: "chart.xyaxis.line") }
            }
        }
        .navigationTitle(s.config.name)
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { try? await store.reload() }
    }

    @ViewBuilder private func controls(_ s: Server) -> some View {
        HStack(spacing: 10) {
            switch s.state {
            case .stopped, .crashed:
                if s.config.archived {
                    Button("Take Out of Archive") { act("unarchive") }.buttonStyle(.bordered)
                } else {
                    Button { act("start") } label: { Label("Start", systemImage: "play.fill").frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent)
                }
            case .installfailed: Button { act("retry_install") } label: { Text("Try Installing Again").frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent)
            case .installing: EmptyView()
            case .starting, .running, .stopping:
                Button { confirming = "stop" } label: { Label("Stop", systemImage: "stop.fill").frame(maxWidth: .infinity) }.buttonStyle(.bordered).disabled(s.state == .stopping)
                Button { confirming = "restart" } label: { Label("Restart", systemImage: "arrow.clockwise").frame(maxWidth: .infinity) }.buttonStyle(.bordered).disabled(s.state != .running)
                Menu {
                    Button("Save World Now", systemImage: "square.and.arrow.down") { act("save") }.disabled(s.state != .running)
                    Button("Force Stop", systemImage: "bolt.slash", role: .destructive) { confirming = "kill" }
                } label: { Image(systemName: "ellipsis").frame(minHeight: 20) }.buttonStyle(.bordered).accessibilityLabel("More")
            }
        }
        .controlSize(.large)
        .confirmationDialog(confirming == "kill" ? "Force stop?" : confirming == "restart" ? "Restart server?" : "Stop server?", isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }), titleVisibility: .visible, presenting: confirming) { a in
            Button(a == "kill" ? "Force Stop" : a == "restart" ? "Restart" : "Stop", role: .destructive) { act(a) }
        } message: { a in
            Text(a == "kill" ? "Progress since the last save will be lost. Use this only when the server no longer reacts." : "The world is saved first. \(s.players.count == 1 ? "1 player" : "\(s.players.count) players") will be disconnected.")
        }
    }
    private func act(_ a: String) { Task { await store.action(id, a) } }
}

// MARK: Performance

struct PerformanceView: View {
    @Environment(Store.self) private var store
    var id: String
    var body: some View {
        let h = store.history[id] ?? []
        List {
            if h.isEmpty {
                ContentUnavailableView("No measurements yet", systemImage: "chart.xyaxis.line", description: Text("They are recorded while the server runs."))
            } else {
                chart("Ticks per second", h, \.tps, "Unavailable for this software", 0...20)
                chart("Milliseconds per tick", h, \.mspt, "Unavailable for this software", nil)
                chart("Processor, percent of the computer", h, \.cpuPercent, "Unavailable", nil)
                chart("Memory, MB", h, { $0.rssMb.map(Double.init) }, "Unavailable", nil)
                chart("Players", h, { $0.players.map(Double.init) }, "Unavailable", nil)
            }
            if let s = store.server(id) {
                Section {
                    LabeledContent("Memory limit", value: megabytes(s.config.resources.maxHeapMb))
                    LabeledContent("Server size on disk", value: s.diskMb.map(megabytes) ?? "Unavailable")
                    LabeledContent("Java", value: "\(s.config.javaMajor)")
                }
            }
        }
        .navigationTitle("Performance")
        .task { if let m: [Metrics] = try? await store.api?.get("servers/\(id)/metrics"), m.count > (store.history[id]?.count ?? 0) { store.history[id] = m } }
    }
    private func chart(_ title: String, _ h: [Metrics], _ v: @escaping (Metrics) -> Double?, _ none: String, _ range: ClosedRange<Double>?) -> some View {
        let p = h.compactMap { m in v(m).map { (m.date, $0) } }
        return Section {
            if let last = p.last {
                VStack(alignment: .leading, spacing: 8) {
                    HStack { Text(title); Spacer(); Text(last.1, format: .number.precision(.fractionLength(0...1))).font(.headline).monospacedDigit() }
                    Chart(p, id: \.0) { q in
                        LineMark(x: .value("Time", q.0), y: .value(title, q.1)).interpolationMethod(.monotone)
                    }
                    .chartYScale(domain: range ?? 0...max(1, (p.map(\.1).max() ?? 1) * 1.15))
                    .frame(height: 130)
                }
                .padding(.vertical, 6)
            } else { LabeledContent(title, value: none) }
        }
    }
}

// MARK: Console

struct ConsoleView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var text = ""
    @State private var search = ""
    @State private var level = "all"
    @State private var follow = true
    @State private var shared: ShareItem?
    @AppStorage("commandHistory") private var saved = ""

    private static let known = ["list", "say ", "time set day", "time set night", "weather clear", "whitelist add ", "whitelist list", "gamemode survival ", "gamemode creative ", "tp ", "give ", "difficulty ", "gamerule ", "save-all", "kick ", "seed", "worldborder get", "help"]
    private var lines: [ConsoleLine] {
        (store.consoles[id] ?? []).filter { (level == "all" || $0.level.lowercased() == level) && (search.isEmpty || $0.text.localizedCaseInsensitiveContains(search)) }
    }
    private var history: [String] { saved.split(separator: "\n").map(String.init) }
    private var suggestions: [String] {
        if text.isEmpty { return Array(history.prefix(6)) }
        let players = store.server(id)?.players.map(\.name) ?? []
        // After the first word, complete player names.
        if let sp = text.lastIndex(of: " ") {
            let (head, tail) = (text[...sp], text[text.index(after: sp)...])
            return players.filter { tail.isEmpty || $0.lowercased().hasPrefix(tail.lowercased()) }.map { head + $0 }
        }
        return Self.known.filter { $0.hasPrefix(text.lowercased()) && $0 != text }
    }

    var body: some View {
        let lines = lines
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 3) {
                    ForEach(lines) { l in
                        Text(l.text).font(.caption.monospaced()).foregroundStyle(color(l.level)).frame(maxWidth: .infinity, alignment: .leading).id(l.id)
                            .contextMenu { Button("Copy Line", systemImage: "doc.on.doc") { UIPasteboard.general.string = l.text } }
                    }
                }
                .padding(.horizontal)
            }
            .defaultScrollAnchor(.bottom)
            .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.containerSize.height >= $0.contentSize.height - 60 } action: { follow = $1 }
            .onChange(of: lines.last?.id) { _, n in if follow, let n { proxy.scrollTo(n, anchor: .bottom) } }
        }
        .overlay { if lines.isEmpty { ContentUnavailableView(search.isEmpty ? "No output yet" : "No matches", systemImage: "terminal") } }
        .safeAreaInset(edge: .bottom) { if store.role >= .admin { input } }
        .searchable(text: $search, placement: .navigationBarDrawer(displayMode: .automatic))
        .navigationTitle("Console")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            Menu("Options", systemImage: "line.3.horizontal.decrease") {
                Picker("Show", selection: $level) { Text("Everything").tag("all"); Text("Warnings").tag("warn"); Text("Errors").tag("error") }
                Button("Copy All", systemImage: "doc.on.doc") { UIPasteboard.general.string = lines.map(\.text).joined(separator: "\n") }
                Button("Share Log", systemImage: "square.and.arrow.up") {
                    let u = FileManager.default.temporaryDirectory.appending(path: "console.log")
                    if (try? lines.map(\.text).joined(separator: "\n").write(to: u, atomically: true, encoding: .utf8)) != nil { shared = ShareItem(url: u) }
                }
            }
        }
        .sheet(item: $shared) { ShareSheet(url: $0.url) }
        .task {
            if store.consoles[id] == nil { store.consoles[id] = [] }
            await store.loadConsole(id)
        }
    }
    private var input: some View {
        VStack(spacing: 8) {
            ScrollView(.horizontal) {
                HStack { ForEach(suggestions, id: \.self) { s in Button(s) { text = s }.font(.footnote.monospaced()).buttonStyle(.bordered) } }.padding(.horizontal)
            }.scrollIndicators(.hidden)
            HStack {
                TextField("Minecraft command", text: $text).font(.body.monospaced()).autocorrectionDisabled().textInputAutocapitalization(.never).submitLabel(.send).onSubmit(send)
                Button("Send", systemImage: "arrow.up.circle.fill", action: send).labelStyle(.iconOnly).font(.title2).disabled(text.isEmpty || store.server(id)?.state != .running)
            }
            .padding(.horizontal, 16).padding(.vertical, 10).glassEffect().padding(.horizontal)
        }
        .padding(.bottom, 8)
    }
    private func send() {
        let c = text.trimmingCharacters(in: .whitespaces)
        guard !c.isEmpty else { return }
        Task {
            if await store.perform({ try await $0.run("POST", "servers/\(id)/command", ["command": c]) }) {
                saved = ([c] + history.filter { $0 != c }).prefix(30).joined(separator: "\n")
                text = ""
            }
        }
    }
    private func color(_ l: String) -> Color {
        switch l.lowercased() { case "error", "fatal": .red; case "warn": .orange; default: .primary }
    }
}

// MARK: Connect

struct NetworkView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var check: NetworkCheck?
    @State private var checking = false
    @State private var address = ""

    var body: some View {
        Loader(load: { try await $0.get("servers/\(id)/network") as NetworkInfo }) { info in
            let n = info.wrappedValue
            let port = n.port == 25565 ? "" : ":\(n.port)"
            List {
                Section {
                    ForEach(n.lan, id: \.self) { AddressRow(address: $0 + port) }
                    if n.lan.isEmpty { Text("The hosting computer has no network connection.") }
                    LabeledContent("Minecraft is answering", value: n.listening != nil ? "Yes" : "No, the server isn't online")
                } header: { Text("On your network") } footer: { Text("For players on the same Wi-Fi or VPN.") }
                Section {
                    if !n.publicAddress.isEmpty {
                        AddressRow(address: n.publicAddress)
                        QRCode(text: n.publicAddress).frame(maxWidth: 220).frame(maxWidth: .infinity)
                        ShareLink("Invite Friends", item: invitation(n.publicAddress))
                    }
                    if store.role >= .admin {
                        TextField("Domain, tunnel or public address", text: $address).autocorrectionDisabled().textInputAutocapitalization(.never).keyboardType(.URL)
                        Button("Save Address") {
                            let a = address.trimmingCharacters(in: .whitespaces)
                            Task { if await store.perform({ try await $0.run("PATCH", "servers/\(id)", ["public_address": a]) }) { info.wrappedValue.publicAddress = a } }
                        }.disabled(address == n.publicAddress)
                    }
                } header: { Text("From anywhere") }
                .onAppear { address = n.publicAddress }
                if store.role >= .admin {
                    Section {
                        Button(checking ? "Testing…" : "Test From the Internet") {
                            checking = true
                            Task { await store.perform { check = try await $0.send("POST", "servers/\(id)/network/check", API.Empty()) }; checking = false }
                        }.disabled(checking)
                        if let c = check {
                            LabeledContent("Address tested", value: c.address)
                            LabeledContent("Result", value: c.reachable == true ? "Reachable" : c.reachable == false ? "Not reachable" : "Unknown")
                            if let e = c.error { Text(e).font(.footnote).foregroundStyle(.secondary) }
                            if let s = c.srv { LabeledContent("SRV record", value: s) }
                        }
                    } footer: { Text("Asks the public service mcsrvstat.us to contact your server's address.") }
                }
                Section("Ways to invite friends") {
                    guide("Tunnel, no router changes", "Playit.gg gives you a public address without port forwarding. Install its program on the hosting computer, sign in there, and add a Minecraft Java tunnel to port \(n.port). Then save the address it gives you above. For two servers you need two tunnels; check Playit's current limits for your plan first.")
                    guide("Port forwarding", "In your router, forward TCP port \(n.port) to \(n.lan.first ?? "the hosting computer") port \(n.port), and give that computer a fixed address. If your provider shares one public address between customers (CGNAT), this can't work; use a tunnel or VPN.\n\nForward only this port. Never forward the engine's own port.")
                    guide("Private VPN", "With Tailscale, ZeroTier or WireGuard on every player's device, friends join through the hosting computer's VPN address. Nothing is open to the internet.")
                    guide("Your own domain", "Optional. Point an A record at your public address. For a port other than 25565, add an SRV record named _minecraft._tcp with port \(n.port).")
                }
            }
        }
        .navigationTitle("Connect")
    }
    private func guide(_ t: String, _ s: String) -> some View { DisclosureGroup(t) { Text(s).font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled) } }
    private func invitation(_ a: String) -> String {
        let c = store.server(id)?.config
        return "Join \(c?.name ?? "my server")!\nMinecraft Java Edition \(c?.mcVersion ?? "")\nAddress: \(a)"
    }
}
struct AddressRow: View {
    @Environment(Store.self) private var store
    var address: String
    var body: some View {
        HStack {
            Text(address).font(.body.monospaced()).textSelection(.enabled)
            Spacer()
            Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = address; Haptics.tap(); store.toast = "Copied" }.labelStyle(.iconOnly).buttonStyle(.borderless)
        }
    }
}

// MARK: Settings

struct ServerSettingsView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var id: String
    @State private var c: ServerConfig?
    @State private var photo: PhotosPickerItem?
    @State private var deleting = false
    @State private var typed = ""
    @State private var copying = false
    @State private var copyName = ""

    var body: some View {
        Form {
            if let live = store.server(id), c != nil {
                let b = Binding(get: { c! }, set: { c = $0 })
                Section("Server") {
                    TextField("Name", text: b.name)
                    TextField("Description", text: b.description, axis: .vertical)
                    Picker("Category", selection: b.category) { ForEach(Array(Set(["Survival", "Creative", "Modded", "Minigames", "Adventure", "Other", b.wrappedValue.category])).sorted(), id: \.self) { Text($0) } }
                    TextField("Port", value: b.port, format: .number.grouping(.never)).keyboardType(.numberPad)
                    PhotosPicker("Choose Server Icon", selection: $photo, matching: .images)
                }
                Section {
                    NavigationLink("Gameplay and World") { PropertiesView(id: id) }
                    NavigationLink("Minecraft Version") { UpdateView(id: id) }
                }
                ResourcesForm(resources: b.resources, host: store.status?.host)
                Section {
                    TextField("Extra Java options", text: Binding(get: { b.wrappedValue.resources.extraJvmArgs.joined(separator: " ") }, set: { b.wrappedValue.resources.extraJvmArgs = $0.split(separator: " ").map(String.init) })).font(.body.monospaced()).autocorrectionDisabled().textInputAutocapitalization(.never)
                } footer: { Text("Only options from the engine's safe list are accepted.") }
                Section("Automation") {
                    Toggle("Start with the computer", isOn: b.automation.autoStart)
                    Toggle("Restart after a crash", isOn: b.automation.restartOnCrash)
                    TextField("Daily restart, for example 04:30", text: b.automation.dailyRestart).keyboardType(.numbersAndPunctuation)
                    Picker("Automatic backups", selection: b.automation.backupIntervalHours) { Text("Off").tag(0); ForEach(Array(Set([1, 3, 6, 12, 24, 48, 168, b.wrappedValue.automation.backupIntervalHours])).filter { $0 > 0 }.sorted(), id: \.self) { Text("Every \($0) hours").tag($0) } }
                    Stepper("Keep \(b.wrappedValue.automation.backupKeep) backups", value: b.automation.backupKeep, in: 1...100)
                    TextField("Second copy in folder (optional)", text: b.automation.backupCopyTo).autocorrectionDisabled().textInputAutocapitalization(.never)
                }
                Section {
                    Toggle("Render the map", isOn: b.map.enabled)
                    Stepper("Player positions every \(b.wrappedValue.map.playerPollSecs) s", value: b.map.playerPollSecs, in: 1...60)
                    Stepper("Look for terrain changes every \(b.wrappedValue.map.regionScanSecs) s", value: b.map.regionScanSecs, in: 5...600, step: 5)
                    Picker("Who may see player positions", selection: b.map.trackingMinRole) { ForEach(Role.allCases, id: \.self) { Text($0 == .owner ? "Owner" : "\($0.title) and above").tag($0) } }
                    TextField("Hidden players, separated by commas", text: Binding(get: { b.wrappedValue.map.hiddenPlayers.joined(separator: ", ") }, set: { b.wrappedValue.map.hiddenPlayers = $0.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) } })).autocorrectionDisabled().textInputAutocapitalization(.never)
                } header: { Text("Map") } footer: { Text("The map reads saved world files. It never changes your world.") }
                Section {
                    Button("Duplicate Server") { copyName = "\(live.config.name) copy"; copying = true }
                    if !live.state.active { Button(live.config.archived ? "Take Out of Archive" : "Archive Server") { Task { await store.action(id, live.config.archived ? "unarchive" : "archive") } } }
                    if store.role == .owner { Button("Delete Server", role: .destructive) { typed = ""; deleting = true }.disabled(live.state.active) }
                } footer: { if live.state.active { Text("Stop the server to archive or delete it.") } }
            }
        }
        .navigationTitle("Settings")
        .toolbar { Button("Save") { save() }.disabled(c == nil || c == store.server(id)?.config) }
        .onAppear { if c == nil { c = store.server(id)?.config } }
        .onChange(of: photo) { Task { await setIcon() } }
        .alert("Duplicate server", isPresented: $copying) {
            TextField("Name", text: $copyName)
            Button("Duplicate") { Task { await store.perform { try await $0.run("POST", "servers/\(id)/duplicate", ["name": copyName]) }; store.reloadSoon() } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Copies the world, settings and content into a separate server.") }
        .alert("Delete this server?", isPresented: $deleting) {
            TextField(store.server(id)?.config.name ?? "", text: $typed).autocorrectionDisabled().textInputAutocapitalization(.never)
            Button("Delete", role: .destructive) { Task { if await store.perform({ try await $0.run("DELETE", "servers/\(id)", ["confirm": typed]) }) { store.reloadSoon(); dismiss() } } }.disabled(typed != store.server(id)?.config.name)
            Button("Cancel", role: .cancel) {}
        } message: { Text("This deletes its world, files and backups for good. Type the server's name to confirm.") }
    }
    private func save() {
        guard let c else { return }
        struct Patch: Encodable { var name, description, category: String; var port: Int?; var resources: Resources; var automation: Automation; var map: MapSettings }
        // Only send a changed port: it can't be edited while the server runs.
        let p = Patch(name: c.name, description: c.description, category: c.category, port: c.port == store.server(id)?.config.port ? nil : c.port, resources: c.resources, automation: c.automation, map: c.map)
        Task {
            if await store.perform({ let _: ServerConfig = try await $0.send("PATCH", "servers/\(id)", p) }) {
                try? await store.reload()
                self.c = store.server(id)?.config
                store.toast = store.server(id)?.state.active == true ? "Saved. Hardware settings apply after a restart." : "Saved"
            }
        }
    }
    private func setIcon() async {
        guard let d = try? await photo?.loadTransferable(type: Data.self), let i = UIImage(data: d) else { return }
        let f = UIGraphicsImageRendererFormat()
        f.scale = 1
        let s = 64 / min(i.size.width, i.size.height)
        let (w, h) = (i.size.width * s, i.size.height * s)
        let png = UIGraphicsImageRenderer(size: .init(width: 64, height: 64), format: f).pngData { _ in i.draw(in: CGRect(x: (64 - w) / 2, y: (64 - h) / 2, width: w, height: h)) }
        if await store.perform({ try await $0.upload("PUT", "servers/\(id)/icon", data: png) }) { store.toast = "Icon set. Players see it after a restart." }
    }
}

struct PropertiesView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var changed: [String: String] = [:]
    @State private var search = ""
    @State private var confirmOffline = false
    private static let choices = ["gamemode": ["survival", "creative", "adventure", "spectator"], "difficulty": ["peaceful", "easy", "normal", "hard"]]

    var body: some View {
        Loader(load: { try await $0.get("servers/\(id)/properties") as [String: String] }) { p in
            let stopped = store.server(id)?.state.active == false
            List {
                if !stopped { Label("Stop the server to change these settings.", systemImage: "lock").foregroundStyle(.secondary) }
                Section {
                    ForEach(p.wrappedValue.keys.sorted().filter { search.isEmpty || $0.localizedCaseInsensitiveContains(search) }, id: \.self) { k in
                        row(k, Binding(get: { changed[k] ?? p.wrappedValue[k] ?? "" }, set: { changed[k] = $0 == p.wrappedValue[k] ? nil : $0 }))
                    }
                }
                .disabled(!stopped)
            }
            .searchable(text: $search)
            .toolbar {
                Button("Save") {
                    let c = changed
                    Task { if await store.perform({ try await $0.run("PUT", "servers/\(id)/properties", c) }) { p.wrappedValue.merge(c) { $1 }; changed = [:] } }
                }.disabled(changed.isEmpty || !stopped)
            }
        }
        .navigationTitle("Gameplay and World")
    }
    @ViewBuilder private func row(_ k: String, _ v: Binding<String>) -> some View {
        let name = k.replacingOccurrences(of: "-", with: " ").replacingOccurrences(of: ".", with: " ").capitalized
        if k == "online-mode" {
            VStack(alignment: .leading, spacing: 4) {
                Toggle("Online Mode", isOn: Binding(get: { v.wrappedValue != "false" }, set: { if $0 { v.wrappedValue = "true" } else { confirmOffline = true } }))
                Text(v.wrappedValue == "false" ? "Off: Minecraft accounts aren't checked. Anyone can join under any name, including an operator's." : "Minecraft accounts are checked when players join.")
                    .font(.caption).foregroundStyle(v.wrappedValue == "false" ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
            }
            .confirmationDialog("Turn online mode off?", isPresented: $confirmOffline, titleVisibility: .visible) {
                Button("Turn Off", role: .destructive) { v.wrappedValue = "false" }
            } message: { Text("Anyone who reaches the server can use any player's name, even yours, and the whitelist can't stop that. Players also get new IDs, so existing inventories can appear empty.") }
        } else if let o = Self.choices[k], o.contains(v.wrappedValue) {
            Picker(name, selection: v) { ForEach(o, id: \.self) { Text($0.capitalized) } }
        } else if ["true", "false"].contains(v.wrappedValue) {
            Toggle(name, isOn: Binding(get: { v.wrappedValue == "true" }, set: { v.wrappedValue = $0 ? "true" : "false" }))
        } else {
            VStack(alignment: .leading, spacing: 2) { Text(name).font(.caption).foregroundStyle(.secondary); TextField("Not set", text: v).autocorrectionDisabled().textInputAutocapitalization(.never) }
        }
    }
}

struct UpdateView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var id: String
    @State private var target: GameVersion?
    var body: some View {
        let c = store.server(id)?.config
        Loader(load: { try await $0.get("versions", ["software": c?.software.rawValue ?? "", "snapshots": "false"]) as [GameVersion] }) { v in
            // The list is newest first; versions below the current one would be downgrades.
            let newer = v.wrappedValue.firstIndex { $0.id == c?.mcVersion }.map { Array(v.wrappedValue[...$0]) } ?? v.wrappedValue
            List {
                Section { LabeledContent("Installed", value: c?.mcVersion ?? "") } footer: { Text("Worlds can't be downgraded in place. To go back, restore a backup made before the update.") }
                Section {
                    ForEach(newer) { g in Button { target = g } label: { LabeledContent(g.id == c?.mcVersion ? "\(g.id), newest build" : g.id, value: String(g.released.prefix(10))) } }
                }
            }
        }
        .navigationTitle("Minecraft Version")
        .alert("Update to \(target?.id ?? "")?", isPresented: Binding(get: { target != nil }, set: { if !$0 { target = nil } }), presenting: target) { g in
            Button("Back Up and Update") {
                Task { if await store.perform({ try await $0.run("POST", "servers/\(id)/update", ["version": g.id]) }) { store.reloadSoon(); dismiss() } }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("The engine makes a backup first. Plugins and mods may not support the new version yet.") }
    }
}
