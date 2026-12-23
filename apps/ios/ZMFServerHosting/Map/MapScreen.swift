import SwiftUI

struct MapTab: View {
    @Environment(Store.self) private var store
    @AppStorage("mapServer") private var chosen = ""
    var body: some View {
        NavigationStack {
            if let s = store.servers.first(where: { $0.id == chosen }) ?? store.servers.first(where: { $0.state == .running }) ?? store.servers.first {
                MapScreen(id: s.id).id(s.id)
                    .toolbar { if store.servers.count > 1 { ToolbarItem(placement: .topBarLeading) { ServerPicker(chosen: s.id) { chosen = $0 } } } }
            } else { ContentUnavailableView("No worlds yet", systemImage: "map", description: Text("Create a server to explore its world here.")) }
        }
    }
}

/// Where the map looks. Shared by the 2D and 3D views so switching keeps the place.
@Observable final class MapCamera {
    nonisolated deinit {}
    var x = 0.0
    var z = 0.0
    /// Points per block in 2D.
    var scale = 0.5
}

struct MapScreen: View {
    enum Mode: String, CaseIterable { case flat = "2D", solid = "3D", globe = "Globe" }
    @Environment(Store.self) private var store
    var id: String
    @AppStorage("mapMode") private var mode = Mode.flat
    @State private var info: MapInfo?
    @State private var error: String?
    @State private var dim = "overworld"
    @State private var camera = MapCamera()
    @State private var saved: [PlayerPosition] = []
    @State private var waypoints: [Waypoint] = []
    @State private var following: String?
    @State private var selected: PlayerPosition?
    @State private var naming = false
    @State private var name = ""
    @State private var listing = false
    @AppStorage("mapPlayers") private var showPlayers = true
    @AppStorage("mapOffline") private var showOffline = false
    @AppStorage("mapWaypoints") private var showWaypoints = true

    private var dimension: MapDimension? { info?.dimensions.first { $0.key == dim } ?? info?.dimensions.first }
    /// Live positions first; saved ones only for players without a live one.
    private var players: [PlayerPosition] {
        guard showPlayers, let d = dimension else { return [] }
        let live = store.positions[id] ?? [:]
        return (Array(live.values) + saved.filter { live[$0.name] == nil }).filter { $0.dimension == d.id && (showOffline || $0.online) }.sorted { $0.name < $1.name }
    }

    var body: some View {
        ZStack {
            if let d = dimension, d.chunks > 0, let info {
                switch mode {
                case .flat: FlatMap(id: id, dim: d, info: info, camera: camera, players: players, waypoints: visibleWaypoints(d), following: $following) { selected = $0 }
                case .solid: SolidMap(id: id, dim: d, camera: camera, players: players).ignoresSafeArea()
                case .globe: GlobeMap(id: id, dim: d, players: players) { x, z in (camera.x, camera.z, mode) = (x, z, .flat) }.ignoresSafeArea()
                }
            } else if let error { ContentUnavailableView("Couldn't load the map", systemImage: "map", description: Text(error)) }
            else if info == nil { ProgressView() }
            else {
                ContentUnavailableView(info?.enabled == false ? "Map rendering is off" : "Nothing mapped yet", systemImage: "map", description: Text(info?.enabled == false ? "Turn it on in the server's settings." : "Terrain appears once a player has joined and Minecraft has saved the world. Recent versions generate almost nothing before that."))
            }
        }
        .safeAreaInset(edge: .bottom) { if dimension != nil { controls } }
        .navigationTitle(dimension?.name ?? "Map")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { menu }
        .task { await load(true) }
        .onChange(of: store.tileChange?.tile.chunks) { Task { await load(false) } }
        .onChange(of: following.flatMap { n in players.first { $0.name == n } }) { _, p in if let p { withAnimation(.linear(duration: 0.4)) { (camera.x, camera.z) = (p.x, p.z) } } }
        .alert("Save this place", isPresented: $naming) {
            TextField("Name", text: $name)
            Button("Save") { put(waypoints + [Waypoint(name: name, x: camera.x.rounded(), y: 64, z: camera.z.rounded(), dimension: dimension?.id ?? "")]) }
            Button("Cancel", role: .cancel) {}
        } message: { Text("X \(Int(camera.x)), Z \(Int(camera.z))") }
        .sheet(item: $selected) { p in playerSheet(p).presentationDetents([.height(260)]) }
        .sheet(isPresented: $listing) { places.presentationDetents([.medium, .large]) }
    }
    private func visibleWaypoints(_ d: MapDimension) -> [Waypoint] { showWaypoints ? waypoints.filter { $0.dimension == d.id } : [] }

    private var controls: some View {
        VStack(spacing: 10) {
            if let d = dimension, let t = d.lastRender {
                Text(d.pending > 0 ? "Rendering, \(d.pending) regions left" : "Terrain updated \(Date(timeIntervalSince1970: Double(t)), format: .relative(presentation: .named))")
                    .font(.caption).padding(.horizontal, 12).padding(.vertical, 6).glassEffect()
            }
            if let f = following { Button("Following \(f)", systemImage: "xmark") { following = nil }.buttonStyle(.glass) }
            Picker("View", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue).tag($0) } }.pickerStyle(.segmented).frame(maxWidth: 300)
        }
        .padding(.bottom, 10)
    }
    private var menu: some View {
        Menu("Map Options", systemImage: "square.3.layers.3d") {
            if let i = info { Picker("Dimension", selection: $dim) { ForEach(i.dimensions) { Text($0.name).tag($0.key) } } }
            Section {
                if info?.canTrack == true {
                    Toggle("Players", isOn: $showPlayers)
                    Toggle("Offline players", isOn: $showOffline)
                }
                Toggle("Places", isOn: $showWaypoints)
            }
            Section {
                Button("Go To…", systemImage: "scope") { listing = true }
                if store.role >= .moderator { Button("Save This Place", systemImage: "mappin") { name = ""; naming = true } }
                if store.role >= .admin { Button("Refresh Terrain", systemImage: "arrow.clockwise") { Task { if await store.perform({ try await $0.run("POST", "servers/\(id)/map/refresh") }) { store.toast = "Rendering again from the last saved world." } } } }
            }
        }
    }
    private func load(_ first: Bool) async {
        guard let api = store.api else { return }
        do {
            let i: MapInfo = try await api.get("servers/\(id)/map")
            info = i
            if first {
                if let s = i.world.spawn, s.count == 3 { (camera.x, camera.z) = (Double(s[0]), Double(s[2])) }
                else if let b = i.dimensions.first?.bounds { (camera.x, camera.z) = (Double(b[0] + b[2]) / 2, Double(b[1] + b[3]) / 2) }
                waypoints = (try? await api.get("servers/\(id)/waypoints")) ?? []
                if i.canTrack { saved = (try? await api.get("servers/\(id)/positions")) ?? [] }
            }
        } catch where !Task.isCancelled { if info == nil { self.error = Store.explain(error) } } catch {}
    }
    private func put(_ w: [Waypoint]) { Task { if await store.perform({ try await $0.run("PUT", "servers/\(id)/waypoints", w) }) { waypoints = w } } }
    private func go(_ x: Double, _ z: Double) { (camera.x, camera.z) = (x, z); if mode == .globe { mode = .flat }; listing = false }

    private var places: some View {
        NavigationStack {
            List {
                if let s = info?.world.spawn, s.count == 3 { Button("World spawn") { go(Double(s[0]), Double(s[2])) } }
                Section("Players") { ForEach(players) { p in Button { go(p.x, p.z) } label: { HStack { HeadView(uuid: p.uuid, size: 28); Text(p.name); Spacer(); Text(age(p)).font(.caption).foregroundStyle(.secondary) } } } }
                if let d = dimension {
                    Section("Places") {
                        ForEach(waypoints.filter { $0.dimension == d.id }) { w in
                            Button { go(w.x, w.z) } label: { LabeledContent(w.name, value: "\(Int(w.x)), \(Int(w.z))") }
                                .swipeActions { if store.role >= .moderator { Button("Delete", role: .destructive) { put(waypoints.filter { $0.id != w.id }) } } }
                        }
                    }
                }
            }
            .tint(.primary)
            .navigationTitle("Go To").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Close", systemImage: "xmark") { listing = false } }
        }
    }
    private func age(_ p: PlayerPosition) -> String { p.live ? "Live" : "Last saved \(p.date.formatted(.relative(presentation: .named)))" }
    private func playerSheet(_ p: PlayerPosition) -> some View {
        // Keep showing the current position while the sheet is open.
        let p = players.first { $0.name == p.name } ?? p
        return VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 14) { HeadView(uuid: p.uuid, size: 52); VStack(alignment: .leading) { Text(p.name).font(.title3.bold()); Text(age(p)).foregroundStyle(.secondary) } }
            Text("X \(Int(p.x))   Y \(Int(p.y))   Z \(Int(p.z))").font(.body.monospacedDigit())
            HStack {
                if p.live { Button("Follow", systemImage: "location.fill") { following = p.name; selected = nil }.buttonStyle(.borderedProminent) }
                Button("Copy Coordinates", systemImage: "doc.on.doc") { UIPasteboard.general.string = "\(Int(p.x)) \(Int(p.y)) \(Int(p.z))"; selected = nil }.buttonStyle(.bordered)
            }
        }
        .padding(24).frame(maxWidth: .infinity, alignment: .leading)
    }
}
