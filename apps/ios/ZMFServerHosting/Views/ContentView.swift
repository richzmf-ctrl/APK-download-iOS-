import SwiftUI
import UniformTypeIdentifiers

/// Installed plugins or mods of one server.
struct ContentView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var tick = 0
    @State private var updates: [ContentUpdate]?
    @State private var browsing = false
    @State private var importing = false
    @State private var unofficial: URL?
    @State private var deleting: InstalledContent?
    @State private var busy = false

    var body: some View {
        Loader(id: tick, load: { try await $0.get("servers/\(id)/content") as [InstalledContent] }) { list in
            List {
                if store.server(id)?.state.active == true { Label("Changes take effect after a restart.", systemImage: "info.circle").foregroundStyle(.secondary) }
                if let updates {
                    Section("Updates") {
                        if updates.isEmpty { Text("Everything from a catalogue is up to date.") }
                        ForEach(updates) { u in
                            HStack {
                                VStack(alignment: .leading) { Text(u.title); Text("\(u.current) → \(u.latest)").font(.caption).foregroundStyle(.secondary) }
                                Spacer()
                                Button("Update") { run { try await $0.run("POST", "servers/\(id)/content", ["provider": u.provider, "project": u.project, "release": u.release]) }; self.updates?.removeAll { $0.id == u.id } }.buttonStyle(.bordered)
                            }
                        }
                    }
                }
                Section {
                    if list.wrappedValue.isEmpty { Text("Nothing installed.").foregroundStyle(.secondary) }
                    ForEach(list.wrappedValue) { c in
                        Toggle(isOn: Binding(get: { c.enabled }, set: { on in run { try await $0.run("PUT", "servers/\(id)/content/file", ["file": c.file, "enabled": "\(on)"]) } })) {
                            VStack(alignment: .leading) {
                                Text(c.title)
                                Text(c.provider == nil ? "Added by hand · \(bytes(c.size))" : "\(c.provider!.capitalized) · \(c.release ?? "")").font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        .swipeActions { Button("Remove", role: .destructive) { deleting = c } }
                    }
                }
            }
        }
        .navigationTitle(store.server(id)?.config.software.contentName ?? "Content")
        .toolbar {
            if busy { ProgressView() }
            Menu("Add", systemImage: "plus") {
                Button("Browse Catalogues", systemImage: "magnifyingglass") { browsing = true }
                Button("Upload a JAR", systemImage: "square.and.arrow.up") { importing = true }
                Button("Check for Updates", systemImage: "arrow.triangle.2.circlepath") { run(refresh: false) { updates = try await $0.get("servers/\(id)/content/updates") } }
            }
        }
        .sheet(isPresented: $browsing, onDismiss: { tick += 1 }) { BrowseView(server: id) }
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "jar") ?? .data, .data]) { unofficial = try? $0.get() }
        .alert("Install an unofficial file?", isPresented: Binding(get: { unofficial != nil }, set: { if !$0 { unofficial = nil } }), presenting: unofficial) { f in
            Button("Install Anyway", role: .destructive) { run { _ = try await $0.upload("PUT", "servers/\(id)/content/file", ["file": f.lastPathComponent], file: f) } }
            Button("Cancel", role: .cancel) {}
        } message: { f in Text("“\(f.lastPathComponent)” doesn't come from a known catalogue. Mods and plugins are programs that run on your hosting computer with the engine's rights. Install it only if you trust its author.") }
        .alert("Remove \(deleting?.title ?? "")?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { c in
            Button("Remove", role: .destructive) { run { try await $0.run("DELETE", "servers/\(id)/content/file", ["file": c.file]) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("Blocks and items from a removed mod disappear from the world.") }
    }
    private func run(refresh: Bool = true, _ f: @escaping (API) async throws -> Void) {
        busy = true
        Task { await store.perform(f); busy = false; if refresh { tick += 1 } }
    }
}

/// Catalogue search, for one server's content or for whole modpacks.
struct BrowseView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    /// nil: browse modpacks.
    var server: String?
    @State private var provider = "modrinth"
    @State private var query = ""
    @State private var hits: [ContentHit] = []
    @State private var more = false
    @State private var loading = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            List {
                if server != nil {
                    Picker("Catalogue", selection: $provider) {
                        Text("Modrinth").tag("modrinth")
                        if store.server(server!)?.config.software.contentName == "Plugins" { Text("Hangar").tag("hangar") }
                        Text("CurseForge").tag("curseforge")
                    }.pickerStyle(.segmented)
                }
                if let error { Text(error).foregroundStyle(.secondary) }
                ForEach(hits) { h in
                    NavigationLink { ReleasesView(server: server, hit: h) } label: {
                        HStack(alignment: .top, spacing: 12) {
                            AsyncImage(url: h.icon.flatMap(URL.init)) { $0.resizable() } placeholder: { Color(.tertiarySystemFill) }.frame(width: 48, height: 48).clipShape(.rect(cornerRadius: 8))
                            VStack(alignment: .leading, spacing: 2) {
                                Text(h.title).font(.headline)
                                Text(h.description).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                                Text("\(h.author) · \(h.downloads.formatted(.number.notation(.compactName))) downloads").font(.caption).foregroundStyle(.secondary)
                                if h.clientSide == "required" { Text("Players need it too").font(.caption).foregroundStyle(.orange) }
                            }
                        }
                    }
                }
                if more { ProgressView().frame(maxWidth: .infinity).onAppear { Task { await load(hits.count) } } }
            }
            .overlay { if loading && hits.isEmpty { ProgressView() } else if !loading, hits.isEmpty, error == nil { ContentUnavailableView.search } }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
            .navigationTitle(server == nil ? "Modpacks" : "Browse")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close", systemImage: "xmark") { dismiss() } } }
            .task(id: provider + query) {
                try? await Task.sleep(for: .milliseconds(query.isEmpty ? 0 : 350))
                if !Task.isCancelled { await load(0) }
            }
        }
    }
    private func load(_ offset: Int) async {
        guard let api = store.api, !loading || offset == 0 else { return }
        loading = true
        defer { loading = false }
        var q = ["provider": provider, "q": query, "offset": "\(offset)"]
        if let server { q["server"] = server } else { q["kind"] = "modpack" }
        do {
            let r: [ContentHit] = try await api.get("content/search", q)
            guard !Task.isCancelled else { return }
            hits = offset == 0 ? r : hits + r.filter { n in !hits.contains { $0.id == n.id } }
            more = r.count >= 20
            error = nil
        } catch where !Task.isCancelled { (self.error, more) = (Store.explain(error), false); if offset == 0 { hits = [] } } catch {}
    }
}
struct ReleasesView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var server: String?
    var hit: ContentHit
    @State private var busy = false
    @State private var pack: ContentRelease?

    var body: some View {
        Loader(load: { a in
            var q = ["provider": hit.provider, "project": hit.id]
            if let server { q["server"] = server }
            return try await a.get("content/releases", q) as [ContentRelease]
        }) { list in
            List {
                Section { Text(hit.description) } footer: { Text("Mods and plugins are programs written by third parties. They run on your hosting computer.") }
                Section("Versions that fit") {
                    if list.wrappedValue.isEmpty { Text("No version fits this server's Minecraft version and software.") }
                    ForEach(list.wrappedValue) { r in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(r.name)
                                Text([r.channel == "release" ? nil : r.channel.capitalized, String(r.date.prefix(10)), r.gameVersions.last].compactMap { $0 }.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("Install") { if server == nil { pack = r } else { install(r) } }.buttonStyle(.bordered).disabled(busy)
                        }
                    }
                }
            }
        }
        .overlay { if busy { ProgressView("Installing…").padding(24).glassEffect(.regular, in: .rect(cornerRadius: 20)) } }
        .navigationTitle(hit.title)
        .navigationBarTitleDisplayMode(.inline)
        .sheet(item: $pack) { r in PackView(title: hit.title) { api, eula, name, mb in
            struct B: Encodable { var project, release: String; var acceptEula: Bool; var name: String; var maxHeapMb: Int }
            let _: API.Empty = try await api.send("POST", "content/modpack", B(project: hit.id, release: r.id, acceptEula: eula, name: name, maxHeapMb: mb))
        } }
    }
    private func install(_ r: ContentRelease) {
        busy = true
        Task {
            if await store.perform({ try await $0.run("POST", "servers/\(server!)/content", ["provider": hit.provider, "project": hit.id, "release": r.id]) }) { store.toast = "\(hit.title) installed."; dismiss() }
            busy = false
        }
    }
}

struct PackView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var title: String
    var create: (API, Bool, String, Int) async throws -> Void
    @State private var name = ""
    @State private var mb = 6144.0
    @State private var eula = false
    @State private var busy = false
    var body: some View {
        NavigationStack {
            Form {
                TextField("Server name", text: $name)
                LabeledContent("Memory limit", value: megabytes(Int(mb)))
                Slider(value: $mb, in: 2048...16384, step: 512) { Text("Memory limit") }
                Section {
                    Link("Read the Minecraft EULA", destination: URL(string: "https://aka.ms/MinecraftEULA")!)
                    Toggle("I accept the Minecraft EULA", isOn: $eula)
                } footer: { Text("Players need the same modpack in their own Minecraft launcher.") }
            }
            .navigationTitle("New Modpack Server")
            .navigationBarTitleDisplayMode(.inline)
            .onAppear { name = title }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel", systemImage: "xmark") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else {
                        Button("Create") { busy = true; Task { if await store.perform({ try await create($0, eula, name, Int(mb)) }) { store.reloadSoon(); store.toast = "\(name) is being installed."; dismiss() }; busy = false } }.disabled(!eula || name.isEmpty)
                    }
                }
            }
        }
    }
}
