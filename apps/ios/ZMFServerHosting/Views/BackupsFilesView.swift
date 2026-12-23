import SwiftUI
import UniformTypeIdentifiers

struct BackupsView: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var restoring: Backup?
    @State private var deleting: Backup?
    @State private var working = false
    @State private var shared: ShareItem?
    @State private var tick = 0

    var body: some View {
        Loader(id: [AnyHashable(tick), AnyHashable(store.events.first { $0.serverId == id && $0.kind.hasPrefix("backup") }?.seq)], load: { try await $0.get("servers/\(id)/backups") as [Backup] }) { list in
            List {
                if list.wrappedValue.isEmpty { ContentUnavailableView("No backups yet", systemImage: "externaldrive", description: Text("Backups are made automatically once a day, unless you change that in Settings.")) }
                ForEach(list.wrappedValue) { b in
                    VStack(alignment: .leading, spacing: 4) {
                        Text((try? Date(b.createdAt, strategy: .iso8601))?.formatted(date: .abbreviated, time: .shortened) ?? b.createdAt).font(.headline)
                        Text("\(reason(b.reason)) · \(b.mcVersion) · \(bytes(b.bytes))").font(.subheadline).foregroundStyle(.secondary)
                        if !b.note.isEmpty { Text(b.note).font(.subheadline) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
                    .contextMenu { if store.role >= .admin { menu(b) } }
                    .swipeActions { if store.role >= .admin { Button("Delete", role: .destructive) { deleting = b }; Button("Restore") { restoring = b }.tint(.orange) } }
                }
            }
        }
        .navigationTitle("Backups")
        .toolbar { if store.role >= .admin { if working { ProgressView() } else { Button("Back Up Now", systemImage: "plus") { run { try await $0.run("POST", "servers/\(id)/backups", ["note": ""]) } } } } }
        .sheet(item: $shared) { ShareSheet(url: $0.url) }
        .alert("Restore this backup?", isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } }), presenting: restoring) { b in
            Button("Restore", role: .destructive) { run { try await $0.run("POST", "servers/\(id)/backups/\(b.id)/restore") } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("The server must be stopped. The current world is kept as another backup first.") }
        .alert("Delete this backup?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { b in
            Button("Delete", role: .destructive) { run { try await $0.run("DELETE", "servers/\(id)/backups/\(b.id)") } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("It can't be recovered.") }
    }
    @ViewBuilder private func menu(_ b: Backup) -> some View {
        Button("Restore", systemImage: "clock.arrow.circlepath") { restoring = b }
        Button("Check for Damage", systemImage: "checkmark.shield") { run("The backup is intact.") { try await $0.run("POST", "servers/\(id)/backups/\(b.id)/verify") } }
        Button("Download", systemImage: "arrow.down.circle") { run { shared = ShareItem(url: try await $0.download("servers/\(id)/backups/\(b.id)", name: "\(store.server(id)?.config.name ?? "server") \(b.createdAt.prefix(10)).zip")) } }
        Button("Delete", systemImage: "trash", role: .destructive) { deleting = b }
    }
    private func run(_ done: String? = nil, _ f: @escaping (API) async throws -> Void) {
        working = true
        Task { if await store.perform(f), let done { store.toast = done }; working = false; tick += 1 }
    }
    private func reason(_ r: String) -> String {
        ["manual": "Manual", "scheduled": "Automatic", "pre-update": "Before update", "pre-content": "Before content change", "pre-config": "Before settings change", "pre-restore": "Before restore", "pre-import": "Before import"][r] ?? r
    }
}

struct FilesView: View {
    @Environment(Store.self) private var store
    var id: String
    var path: String
    @State private var tick = 0
    @State private var naming: (op: String, file: String)?
    @State private var text = ""
    @State private var deleting: FileEntry?
    @State private var importing = false
    @State private var shared: ShareItem?
    @State private var busy = false
    static let editable = ["txt", "json", "yml", "yaml", "toml", "properties", "cfg", "conf", "log", "mcmeta", "mcfunction", "md", "snbt", "json5", "csv", "xml", "ini"]

    private func full(_ n: String) -> String { path.isEmpty ? n : "\(path)/\(n)" }
    var body: some View {
        Loader(id: tick, load: { try await $0.get("servers/\(id)/files", ["path": path]) as [FileEntry] }) { list in
            List {
                if list.wrappedValue.isEmpty { Text("This folder is empty.").foregroundStyle(.secondary) }
                ForEach(list.wrappedValue) { f in
                    row(f)
                        .contextMenu { menu(f) }
                        .swipeActions { Button("Delete", role: .destructive) { deleting = f } }
                }
            }
        }
        .navigationTitle(path.isEmpty ? "Files" : (path as NSString).lastPathComponent)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if busy { ProgressView() }
            Menu("Add", systemImage: "plus") {
                Button("Upload File", systemImage: "square.and.arrow.up") { importing = true }
                Button("New Folder", systemImage: "folder.badge.plus") { text = ""; naming = ("mkdir", "") }
                Button("New Text File", systemImage: "doc.badge.plus") { text = ""; naming = ("new", "") }
                if path.isEmpty { Button("Download World", systemImage: "globe") { run { shared = ShareItem(url: try await $0.download("servers/\(id)/world", name: "world.zip")) } } }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { r in
            guard let files = try? r.get() else { return }
            run { a in for f in files { _ = try await a.upload("PUT", "servers/\(id)/files/content", ["path": full(f.lastPathComponent)], file: f) } }
        }
        .sheet(item: $shared) { ShareSheet(url: $0.url) }
        .alert("Name", isPresented: Binding(get: { naming != nil }, set: { if !$0 { naming = nil } }), presenting: naming) { n in
            TextField("Name", text: $text).autocorrectionDisabled().textInputAutocapitalization(.never)
            Button("OK") {
                let t = text
                run { a in
                    switch n.op {
                    case "mkdir": try await a.run("POST", "servers/\(id)/files/op", ["op": "mkdir", "path": full(t)])
                    case "new": try await a.upload("PUT", "servers/\(id)/files/content", ["path": full(t)], data: Data())
                    // Moving and copying take a path from the server's folder, so files can change folders.
                    default: try await a.run("POST", "servers/\(id)/files/op", ["op": n.op, "path": full(n.file), "to": t])
                    }
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: { n in if ["move", "copy", "unzip"].contains(n.op) { Text("Path inside the server's folder") } }
        .alert("Delete \(deleting?.name ?? "")?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { f in
            Button("Delete", role: .destructive) { run { try await $0.run("DELETE", "servers/\(id)/files", ["path": full(f.name)]) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("It is deleted from the hosting computer.") }
    }
    @ViewBuilder private func row(_ f: FileEntry) -> some View {
        let ext = (f.name as NSString).pathExtension.lowercased()
        let label = Label { VStack(alignment: .leading) { Text(f.name); if !f.dir { Text(bytes(f.size)).font(.caption).foregroundStyle(.secondary) } } } icon: { Image(systemName: f.dir ? "folder.fill" : "doc") }
        if f.dir { NavigationLink { FilesView(id: id, path: full(f.name)) } label: { label } }
        else if ["dat", "nbt", "dat_old"].contains(ext) { NavigationLink { NBTView(id: id, path: full(f.name)) } label: { label } }
        else if Self.editable.contains(ext), f.size < 1_000_000 { NavigationLink { EditorView(id: id, path: full(f.name)) } label: { label } }
        else { label }
    }
    @ViewBuilder private func menu(_ f: FileEntry) -> some View {
        if !f.dir { Button("Download", systemImage: "arrow.down.circle") { run { shared = ShareItem(url: try await $0.download("servers/\(id)/files/content", ["path": full(f.name)], name: f.name)) } } }
        Button("Rename or Move", systemImage: "pencil") { text = full(f.name); naming = ("move", f.name) }
        Button("Duplicate", systemImage: "plus.square.on.square") { text = full(f.name) + " copy"; naming = ("copy", f.name) }
        if f.name.hasSuffix(".zip") { Button("Extract", systemImage: "archivebox") { text = full(String(f.name.dropLast(4))); naming = ("unzip", f.name) } }
        else { Button("Compress", systemImage: "archivebox") { run { try await $0.run("POST", "servers/\(id)/files/op", ["op": "zip", "path": full(f.name), "to": full(f.name + ".zip")]) } } }
        Button("Delete", systemImage: "trash", role: .destructive) { deleting = f }
    }
    private func run(_ f: @escaping (API) async throws -> Void) {
        busy = true
        Task { await store.perform(f); busy = false; tick += 1 }
    }
}

struct EditorView: View {
    @Environment(Store.self) private var store
    var id: String
    var path: String
    @State private var original: String?
    var body: some View {
        Loader(load: { String(decoding: try await $0.data("servers/\(id)/files/content", ["path": path]), as: UTF8.self) }) { t in
            TextEditor(text: t).font(.footnote.monospaced()).autocorrectionDisabled().textInputAutocapitalization(.never).padding(.horizontal, 8)
                .onAppear { if original == nil { original = t.wrappedValue } }
                .toolbar {
                    Button("Save") { let s = t.wrappedValue; Task { if await store.perform({ try await $0.upload("PUT", "servers/\(id)/files/content", ["path": path], data: Data(s.utf8)) }) { original = s; store.toast = "Saved" } } }
                        .disabled(original == nil || original == t.wrappedValue)
                }
        }
        .navigationTitle((path as NSString).lastPathComponent)
        .navigationBarTitleDisplayMode(.inline)
    }
}
struct NBTView: View {
    var id: String
    var path: String
    var body: some View {
        Loader(load: { a in
            let d = try await a.data("servers/\(id)/files/nbt", ["path": path])
            let o = try JSONSerialization.jsonObject(with: d, options: .fragmentsAllowed)
            return String(decoding: try JSONSerialization.data(withJSONObject: o, options: [.prettyPrinted, .sortedKeys, .fragmentsAllowed]), as: UTF8.self).components(separatedBy: "\n")
        }) { lines in
            ScrollView([.vertical, .horizontal]) {
                LazyVStack(alignment: .leading, spacing: 1) { ForEach(Array(lines.wrappedValue.enumerated()), id: \.offset) { Text($1).font(.caption.monospaced()).fixedSize() } }.padding()
            }
        }
        .navigationTitle((path as NSString).lastPathComponent)
        .navigationBarTitleDisplayMode(.inline)
    }
}
