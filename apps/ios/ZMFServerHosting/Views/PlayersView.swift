import SwiftUI

struct PlayersTab: View {
    @Environment(Store.self) private var store
    @AppStorage("playersServer") private var chosen = ""
    var body: some View {
        NavigationStack {
            Group {
                if store.role < .moderator { ContentUnavailableView("Not available", systemImage: "person.2.slash", description: Text("This device has read-only access.")) }
                else if let s = store.servers.first(where: { $0.id == chosen }) ?? store.servers.first(where: { $0.state == .running }) ?? store.servers.first {
                    PlayersView(id: s.id).id(s.id)
                        .toolbar { if store.servers.count > 1 { ServerPicker(chosen: s.id) { chosen = $0 } } }
                } else { ContentUnavailableView("No servers yet", systemImage: "person.2", description: Text("Create a server to see its players.")) }
            }
        }
    }
}
struct ServerPicker: View {
    @Environment(Store.self) private var store
    var chosen: String
    var pick: (String) -> Void
    var body: some View {
        Menu {
            Picker("Server", selection: Binding(get: { chosen }, set: pick)) { ForEach(store.servers) { Text($0.config.name).tag($0.id) } }
        } label: { Label(store.server(chosen)?.config.name ?? "Server", systemImage: "server.rack").labelStyle(.titleAndIcon) }
    }
}

struct PlayersView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var search = ""
    @State private var adding = false
    @State private var name = ""
    @State private var tick = 0

    var body: some View {
        Loader(id: [AnyHashable(tick), AnyHashable(store.server(id)?.players.map(\.name))], load: { try await $0.get("servers/\(id)/players") as [PlayerRecord] }) { list in
            let l = list.wrappedValue.filter { search.isEmpty || $0.name.localizedCaseInsensitiveContains(search) }
            List {
                section("Online", l.filter(\.online))
                section("Offline", l.filter { !$0.online && !$0.banned })
                section("Banned", l.filter(\.banned))
                if l.isEmpty { ContentUnavailableView(search.isEmpty ? "No players yet" : "No matches", systemImage: "person.2", description: Text(search.isEmpty ? "Players appear here once they join or are whitelisted." : "")) }
            }
        }
        .searchable(text: $search)
        .navigationTitle("Players")
        .toolbar { Button("Add to Whitelist", systemImage: "person.badge.plus") { name = ""; adding = true }.disabled(store.server(id)?.state != .running) }
        .alert("Add to whitelist", isPresented: $adding) {
            TextField("Minecraft name", text: $name).autocorrectionDisabled().textInputAutocapitalization(.never)
            Button("Add") { Task { await playerAction(store, id, "whitelist_add", name); try? await Task.sleep(for: .seconds(1)); tick += 1 } }
            Button("Cancel", role: .cancel) {}
        }
    }
    @ViewBuilder private func section(_ t: String, _ p: [PlayerRecord]) -> some View {
        if !p.isEmpty {
            Section(t) {
                ForEach(p) { r in
                    NavigationLink { PlayerDetailView(server: id, player: r) { tick += 1 } } label: {
                        HStack(spacing: 12) {
                            HeadView(uuid: r.uuid)
                            VStack(alignment: .leading) {
                                Text(r.name)
                                Text([r.op ? "Operator" : nil, r.whitelisted ? "Whitelisted" : nil, r.online ? r.since.map { "Online for \(duration(Int(Date.now.timeIntervalSince1970) - $0))" } : r.lastJoined.map { "Joined \(Date(timeIntervalSince1970: Double($0)).formatted(.relative(presentation: .named)))" }].compactMap { $0 }.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
        }
    }
}
func playerAction(_ store: Store, _ id: String, _ action: String, _ player: String, _ value: String = "") async {
    await store.perform { try await $0.run("POST", "servers/\(id)/players/action", ["action": action, "player": player, "value": value]) }
}

struct PlayerDetailView: View {
    @Environment(Store.self) private var store
    var server: String
    var player: PlayerRecord
    var changed: () -> Void
    @State private var asking: String?
    @State private var value = ""

    var body: some View {
        List {
            Section {
                HStack(spacing: 16) {
                    HeadView(uuid: player.uuid, size: 72)
                    VStack(alignment: .leading) {
                        Text(player.name).font(.title2.bold())
                        Text(online ? "Online" : player.banned ? "Banned" : "Offline").foregroundStyle(.secondary)
                    }
                }
                if let p = store.positions[server]?[player.name] {
                    LabeledContent(p.live ? "Live position" : "Last saved position", value: "\(Int(p.x)), \(Int(p.y)), \(Int(p.z))")
                    LabeledContent("Dimension", value: p.dimension.replacingOccurrences(of: "minecraft:", with: "").replacingOccurrences(of: "_", with: " ").capitalized)
                }
            }
            if store.server(server)?.state == .running {
                Section {
                    if online {
                        Button("Kick…") { ask("kick") }
                        if store.role >= .admin {
                            Menu("Change Game Mode") { ForEach(["survival", "creative", "adventure", "spectator"], id: \.self) { m in Button(m.capitalized) { act("gamemode", m) } } }
                            Button("Teleport…") { ask("teleport") }
                        }
                    }
                    Button(player.whitelisted ? "Remove From Whitelist" : "Add to Whitelist") { act(player.whitelisted ? "whitelist_remove" : "whitelist_add") }
                    if store.role >= .admin { Button(player.op ? "Remove Operator" : "Make Operator…") { if player.op { act("deop") } else { ask("op") } } }
                    if player.banned { Button("Lift Ban") { act("unban") } } else { Button("Ban…", role: .destructive) { ask("ban") } }
                }
            } else { Section { Text("Start the server to manage this player.").foregroundStyle(.secondary) } }
            if let u = player.uuid {
                PlayerData(server: server, uuid: u)
            }
        }
        .navigationTitle(player.name)
        .navigationBarTitleDisplayMode(.inline)
        .alert(asking == "teleport" ? "Teleport \(player.name)" : asking == "op" ? "Make \(player.name) an operator?" : "\(asking?.capitalized ?? "") \(player.name)?", isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }), presenting: asking) { a in
            if a != "op" { TextField(a == "teleport" ? "X Y Z, or a player's name" : "Reason (optional)", text: $value).autocorrectionDisabled() }
            Button(a == "teleport" ? "Teleport" : a == "op" ? "Make Operator" : a.capitalized, role: a == "teleport" ? nil : .destructive) { act(a, value) }
            Button("Cancel", role: .cancel) {}
        } message: { a in if a == "op" { Text("Operators can run every command inside the game.") } }
    }
    private var online: Bool { store.server(server)?.players.contains { $0.name == player.name } == true }
    private func ask(_ a: String) { value = ""; asking = a }
    private func act(_ a: String, _ v: String = "") { Task { await playerAction(store, server, a, player.name, v); try? await Task.sleep(for: .seconds(1)); changed() } }
}

/// Data from the world's save files; its age is always shown.
private struct PlayerData: View {
    @Environment(Store.self) private var store
    var server: String
    var uuid: String
    @State private var d: PlayerDetail?
    @State private var error: String?
    var body: some View {
        Group {
            if let d {
                Section {
                    if let h = d.health { LabeledContent("Health", value: "\(Int(h.rounded(.up))) of 20") }
                    if let f = d.food { LabeledContent("Food", value: "\(Int(f)) of 20") }
                    if let x = d.xpLevel { LabeledContent("Level", value: "\(Int(x))") }
                    if let p = d.lastPosition { LabeledContent("Position when saved", value: "\(Int(p.x)), \(Int(p.y)), \(Int(p.z))") }
                    if let t = d.playTicks { LabeledContent("Time played", value: duration(t / 20)) }
                    if let n = d.deaths { LabeledContent("Deaths", value: "\(n)") }
                    if let k = d.mobKills { LabeledContent("Mobs killed", value: "\(k)") }
                    if let i = d.inventory { NavigationLink("Inventory (\(i.count))") { items("Inventory", i) } }
                    if let i = d.enderChest { NavigationLink("Ender chest (\(i.count))") { items("Ender Chest", i) } }
                    if let a = d.advancements { NavigationLink("Advancements (\(a.count))") { List(a, id: \.self) { Text(clean($0)) }.navigationTitle("Advancements") } }
                } header: { Text("Saved player data") } footer: {
                    if let s = d.dataSaved { Text("Saved by Minecraft \(Date(timeIntervalSince1970: Double(s)), format: .relative(presentation: .named)). Not live.") }
                }
                if let s = d.sessions, !s.isEmpty {
                    Section("Recent sessions") {
                        ForEach(Array(s.prefix(20).enumerated()), id: \.offset) { _, x in
                            LabeledContent(Date(timeIntervalSince1970: Double(x.joined)).formatted(date: .abbreviated, time: .shortened), value: x.left.map { duration($0 - x.joined) } ?? "Now")
                        }
                    }
                }
            } else if let error { Text(error).foregroundStyle(.secondary) } else { ProgressView() }
        }
        .task {
            guard let api = store.api else { return }
            do { d = try await api.get("servers/\(server)/players/\(uuid)") } catch { self.error = Store.explain(error) }
        }
    }
    private func items(_ t: String, _ i: [ItemStack]) -> some View {
        List(Array(i.enumerated()), id: \.offset) { _, s in LabeledContent(clean(s.id ?? "Unknown item"), value: "\(s.count ?? 1)") }.navigationTitle(t)
    }
    private func clean(_ s: String) -> String { s.replacingOccurrences(of: "minecraft:", with: "").replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "/", with: ": ").capitalized }
}

// MARK: Applications

struct ApplicationsView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var tick = 0
    @State private var filter = "pending"
    var body: some View {
        Loader(id: [AnyHashable(tick), AnyHashable(store.events.first { $0.kind == "smp_application" }?.seq)], load: { try await $0.get("servers/\(id)/applications") as [JoinApplication] }) { list in
            let l = list.wrappedValue.filter { $0.status == filter }
            List {
                Picker("Show", selection: $filter) { Text("Waiting").tag("pending"); Text("Accepted").tag("accepted"); Text("Rejected").tag("rejected") }.pickerStyle(.segmented)
                if l.isEmpty { ContentUnavailableView("Nothing here", systemImage: "tray") }
                ForEach(l) { a in
                    Section {
                        LabeledContent("Minecraft name", value: a.player)
                        if a.kind != "player" { LabeledContent("Applies as", value: a.kind.capitalized) }
                        ForEach(Array(a.answers.enumerated()), id: \.offset) { _, q in VStack(alignment: .leading) { Text(q.question).font(.caption).foregroundStyle(.secondary); Text(q.answer) } }
                        if !a.social.isEmpty { LabeledContent("Social account, check by hand", value: a.social) }
                        HStack {
                            if a.status != "accepted" { Button("Accept") { decide(a, "accepted") }.buttonStyle(.borderedProminent) }
                            if a.status != "rejected" { Button("Reject") { decide(a, "rejected") }.buttonStyle(.bordered) }
                        }
                    } header: { Text(Date(timeIntervalSince1970: Double(a.created)), format: .dateTime.day().month().hour().minute()) }
                }
            }
        }
        .navigationTitle("SMP Applications")
        .toolbar { if store.role >= .admin { NavigationLink { FormEditor(id: id) } label: { Label("Edit Form", systemImage: "square.and.pencil") } } }
    }
    private func decide(_ a: JoinApplication, _ s: String) {
        struct R: Decodable { var whitelisted: String }
        Task {
            await store.perform {
                let r: R = try await $0.send("POST", "servers/\(id)/applications/\(a.id)", ["status": s])
                if s == "accepted" { store.toast = r.whitelisted == "now" ? "\(a.player) is on the whitelist." : r.whitelisted == "next_start" ? "\(a.player) is whitelisted when the server next starts." : "Accepted" }
            }
            tick += 1
        }
    }
}
struct FormEditor: View {
    @Environment(Store.self) private var store
    var id: String
    var body: some View {
        Loader(load: { a in (try await a.get("servers/\(id)/form") as FormState, try await a.get("servers/\(id)/network") as NetworkInfo) }) { v in
            let f = v.0.form
            let link = "http://\(store.api?.connection.host ?? v.1.wrappedValue.lan.first ?? "localhost"):\(v.0.wrappedValue.port)/join/\(f.wrappedValue.token)"
            Form {
                Section {
                    Toggle("Accept applications", isOn: f.open)
                    if !v.0.wrappedValue.listenerEnabled { Text("The application page is switched off for the whole engine. The owner can turn it on under More, Engine Settings.").foregroundStyle(.orange) }
                    if f.wrappedValue.open, !f.wrappedValue.token.isEmpty {
                        Text(link).font(.footnote.monospaced()).textSelection(.enabled)
                        if let u = URL(string: link) { ShareLink("Share Form", item: u) }
                        Button("Make a New Link", role: .destructive) { f.wrappedValue.token = "new"; save(v) }
                    }
                } footer: { Text("Works on your network or VPN. To share it publicly, put it behind a tunnel or reverse proxy with HTTPS.") }
                Section("Page") {
                    TextField("Title", text: f.title)
                    TextField("Introduction", text: f.intro, axis: .vertical)
                    TextField("Rules", text: f.rules, axis: .vertical)
                }
                Section("Questions") {
                    ForEach(f.wrappedValue.questions.indices, id: \.self) { i in
                        TextField("Question", text: Binding(get: { i < f.wrappedValue.questions.count ? f.wrappedValue.questions[i] : "" }, set: { if i < f.wrappedValue.questions.count { f.wrappedValue.questions[i] = $0 } }), axis: .vertical)
                    }
                    .onDelete { f.wrappedValue.questions.remove(atOffsets: $0) }
                    Button("Add Question", systemImage: "plus") { f.wrappedValue.questions.append("") }
                }
                Section {
                    Toggle("Also accept staff applications", isOn: f.staffOpen)
                    TextField("Social media request (optional)", text: f.socialRequirement, axis: .vertical)
                } footer: { Text("The app can't check whether someone follows an account. You verify it yourself before accepting.") }
            }
            .toolbar { Button("Save") { save(v) } }
        }
        .navigationTitle("Application Form")
    }
    private func save(_ v: Binding<(FormState, NetworkInfo)>) {
        var f = v.wrappedValue.0.form
        f.questions.removeAll { $0.trimmingCharacters(in: .whitespaces).isEmpty }
        Task { if await store.perform({ v.wrappedValue.0.form = try await $0.send("PUT", "servers/\(id)/form", f) }) { store.toast = "Saved" } }
    }
}
