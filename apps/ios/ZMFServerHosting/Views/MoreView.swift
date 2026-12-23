import SwiftUI
import UniformTypeIdentifiers

struct MoreView: View {
    @Environment(Store.self) private var store
    @AppStorage("appearance") private var appearance = "dark"
    @State private var leaving = false
    @State private var modpacks = false
    @State private var importing = false
    @State private var picked: PickedFile?
    struct PickedFile: Identifiable { let url: URL; var id: URL { url } }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    NavigationLink { EventsView() } label: { Label("Activity", systemImage: "bell") }
                    NavigationLink { ExternalServersView() } label: { Label("Servers Hosted Elsewhere", systemImage: "network") }
                    if store.role >= .admin {
                        Button { modpacks = true } label: { Label("Browse Modpacks", systemImage: "shippingbox") }
                        Button { importing = true } label: { Label("Import Modpack File", systemImage: "square.and.arrow.down") }
                    }
                }
                Section("Engine") {
                    if store.role >= .admin { NavigationLink { EngineSettingsView() } label: { Label("Engine Settings", systemImage: "gearshape") } }
                    if store.role == .owner {
                        NavigationLink { DevicesView() } label: { Label("Paired Devices", systemImage: "iphone") }
                        NavigationLink { AuditView() } label: { Label("Audit Log", systemImage: "list.bullet.rectangle") }
                    }
                    if let s = store.status {
                        LabeledContent("Computer", value: s.engineName)
                        LabeledContent("System", value: s.os)
                        LabeledContent("Processor", value: s.host.cpuName)
                        LabeledContent("Engine", value: "\(s.version), \(megabytes(s.host.engineRssMb))")
                    }
                    LabeledContent("Your role", value: store.role.title)
                }
                Section {
                    Picker("Appearance", selection: $appearance) { Text("Dark").tag("dark"); Text("Light").tag("light"); Text("Automatic").tag("system") }
                    NavigationLink("About") { AboutView() }
                    Button("Disconnect This iPhone", role: .destructive) { leaving = true }
                }
            }
            .navigationTitle("More")
            .sheet(isPresented: $modpacks) { BrowseView(server: nil) }
            .fileImporter(isPresented: $importing, allowedContentTypes: [UTType(filenameExtension: "mrpack") ?? .data, .data]) { if let u = try? $0.get() { picked = PickedFile(url: u) } }
            .sheet(item: $picked) { p in
                PackView(title: p.url.deletingPathExtension().lastPathComponent) { api, eula, name, mb in
                    _ = try await api.upload("POST", "modpacks/import", ["accept_eula": "\(eula)", "max_heap_mb": "\(mb)", "name": name], file: p.url)
                }
            }
            .alert("Disconnect?", isPresented: $leaving) {
                Button("Disconnect", role: .destructive) { Task { await store.signOut() } }
                Button("Cancel", role: .cancel) {}
            } message: { Text("Your servers keep running. You need a new pairing code to connect again.") }
        }
    }
}

struct AboutView: View {
    var body: some View {
        List {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    Text("ZMF Server Hosting").font(.title2.bold())
                    Text("V0.1.0 — The Beginning").foregroundStyle(.secondary)
                    Text("Two worlds. Endless adventures.")
                }.padding(.vertical, 8)
                LabeledContent("Developed by", value: "ZMF Technologies")
            } footer: { Text("Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.") }
            Section("How it works") {
                Text("Your servers run in the hosting engine on your computer. This app talks to it directly over an encrypted connection and trusts only the certificate it received while pairing. There is no cloud service in between.")
                Text("Alerts arrive while the app is open. In the background iOS decides when the app may check for new ones, so they can be late.")
            }
        }.navigationTitle("About")
    }
}

struct EngineSettingsView: View {
    @Environment(Store.self) private var store
    @State private var key = ""
    var body: some View {
        Loader(load: { try await $0.get("settings") as EngineSettings }) { s in
            Form {
                Section {
                    TextField("Engine name", text: s.engineName).onSubmit { put(["engine_name": s.wrappedValue.engineName]) }
                    Toggle("Resume servers when the computer starts", isOn: bind(s, \.resumeServers, "resume_servers"))
                } footer: { Text("Servers that were running before a restart or crash of the computer start again.") }
                Section {
                    Toggle("SMP application page", isOn: bind(s, \.communityEnabled, "community_enabled"))
                    LabeledContent("Port", value: "\(s.wrappedValue.communityPort)")
                } footer: { Text("A separate web page without any control over servers. Takes effect after the engine restarts.") }
                Section {
                    if s.wrappedValue.curseforgeConfigured {
                        LabeledContent("CurseForge key", value: "Saved")
                        Button("Remove Key", role: .destructive) { put(["curseforge_key": String?.none]); s.wrappedValue.curseforgeConfigured = false }
                    } else {
                        SecureField("CurseForge API key", text: $key)
                        Button("Save Key") { put(["curseforge_key": key]); s.wrappedValue.curseforgeConfigured = true; key = "" }.disabled(key.isEmpty)
                    }
                } footer: { Text("CurseForge requires a personal key from console.curseforge.com. Modrinth and Hangar need none.") }
                Section {
                    ForEach(EngineEvent.kinds, id: \.0) { k, title in
                        Toggle(title, isOn: Binding(get: { !s.wrappedValue.muted.contains(k) }, set: { on in
                            s.wrappedValue.muted.removeAll { $0 == k }
                            if !on { s.wrappedValue.muted.append(k) }
                            put(["muted": s.wrappedValue.muted])
                        }))
                    }
                } header: { Text("Alerts") } footer: { Text("Applies to every paired device.") }
            }
            .disabled(store.role < .owner)
        }
        .navigationTitle("Engine Settings")
    }
    private func bind(_ s: Binding<EngineSettings>, _ k: WritableKeyPath<EngineSettings, Bool>, _ name: String) -> Binding<Bool> {
        Binding(get: { s.wrappedValue[keyPath: k] }, set: { s.wrappedValue[keyPath: k] = $0; put([name: $0]) })
    }
    private func put<T: Encodable>(_ v: [String: T]) { Task { await store.perform { let _: API.Empty = try await $0.send("PUT", "settings", v) } } }
}

struct DevicesView: View {
    @Environment(Store.self) private var store
    @State private var tick = 0
    @State private var adding = false
    var body: some View {
        Loader(id: tick, load: { try await $0.get("devices") as [Device] }) { l in
            List(l.wrappedValue) { d in
                VStack(alignment: .leading) {
                    Text(d.name) + Text(d.id == store.api?.connection.deviceId ? " (this device)" : "").foregroundStyle(.secondary)
                    Text("\(d.role.title) · last seen \(Date(timeIntervalSince1970: Double(d.lastSeen)).formatted(.relative(presentation: .named)))").font(.caption).foregroundStyle(.secondary)
                }
                .swipeActions { if d.id != store.api?.connection.deviceId { Button("Revoke", role: .destructive) { Task { await store.perform { try await $0.run("DELETE", "devices/\(d.id)") }; tick += 1 } } } }
            }
        }
        .navigationTitle("Paired Devices")
        .toolbar { Button("Pair Another Device", systemImage: "plus") { adding = true } }
        .sheet(isPresented: $adding, onDismiss: { tick += 1 }) { InviteDeviceView() }
    }
}
struct InviteDeviceView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var role = Role.moderator
    @State private var offer: PairingOffer?
    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Access", selection: $role) { ForEach(Role.allCases, id: \.self) { Text($0.title).tag($0) } }.disabled(offer != nil)
                } footer: {
                    Text(["readonly": "Sees server status and map terrain.", "moderator": "Also reads the console and manages players and applications.", "admin": "Also runs commands and changes servers, files and content.", "owner": "Full control, including deleting servers and pairing devices."][role.rawValue]!)
                }
                if let o = offer {
                    let link = "zmfhosting://pair?host=\(store.api?.connection.host ?? "")&port=\(o.port)&code=\(o.code)&fp=\(o.fingerprint)"
                    Section {
                        QRCode(text: link).frame(maxWidth: 260).frame(maxWidth: .infinity)
                        LabeledContent("Code", value: o.code).monospaced()
                    } footer: { Text("Scan it with the app on the other device. Works once, for 10 minutes. Anyone who sees this code can use it.") }
                } else {
                    Button("Create Pairing Code") { Task { await store.perform { offer = try await $0.send("POST", "pairing-codes", ["role": role]) } } }
                }
            }
            .navigationTitle("Pair a Device").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close", systemImage: "xmark") { dismiss() } } }
        }
    }
}
struct AuditView: View {
    var body: some View {
        Loader(load: { try await $0.get("audit") as [AuditEntry] }) { l in
            List(l.wrappedValue) { e in
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(e.actor) · \(e.action)").font(.subheadline)
                    if !e.detail.isEmpty { Text(e.detail).font(.caption.monospaced()).foregroundStyle(.secondary) }
                    Text("\(Date(timeIntervalSince1970: Double(e.time)).formatted(date: .abbreviated, time: .standard)) · \(e.status < 400 ? "Allowed" : "Refused (\(e.status))")").font(.caption).foregroundStyle(e.status < 400 ? Color.secondary : .red)
                }
            }
        }.navigationTitle("Audit Log")
    }
}

// MARK: Servers hosted elsewhere

struct ExternalServersView: View {
    @Environment(Store.self) private var store
    @State private var adding = false
    @State private var tick = 0
    var body: some View {
        Loader(id: tick, load: { try await $0.get("external") as [ExternalServer] }) { l in
            List {
                if l.wrappedValue.isEmpty { ContentUnavailableView("No connections", systemImage: "network", description: Text("Add a server from a hosting company or another computer to see its status here.")) }
                ForEach(l.wrappedValue) { s in NavigationLink { ExternalServerView(server: s) { tick += 1 } } label: { VStack(alignment: .leading) { Text(s.name); Text(s.address).font(.caption).foregroundStyle(.secondary) } } }
            }
        }
        .navigationTitle("Hosted Elsewhere")
        .toolbar { if store.role >= .admin { Button("Add", systemImage: "plus") { adding = true } } }
        .sheet(isPresented: $adding) { AddExternalView { tick += 1 } }
    }
}
struct ExternalServerView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var server: ExternalServer
    var changed: () -> Void
    @State private var command = ""
    @State private var output = ""
    @State private var removing = false
    var body: some View {
        Loader(load: { try await $0.get("external/\(server.id)") as ExternalServer }) { b in
            let s = b.wrappedValue
            List {
                Section {
                    LabeledContent("Address", value: s.address)
                    if let p = s.status {
                        LabeledContent("Status", value: "Online")
                        LabeledContent("Players", value: "\(p.online) of \(p.max)")
                        LabeledContent("Version", value: p.version)
                        LabeledContent("Response time", value: "\(p.latencyMs) ms")
                        if !p.sample.isEmpty { LabeledContent("Playing", value: p.sample.joined(separator: ", ")) }
                    } else { LabeledContent("Status", value: "Not answering"); if let e = s.statusError { Text(e).font(.footnote).foregroundStyle(.secondary) } }
                    if let e = s.panelError { Text("Hosting panel: \(e)").font(.footnote).foregroundStyle(.red) }
                }
                if s.capabilities.power, store.role >= .admin {
                    Section { ForEach(["start", "restart", "stop"], id: \.self) { a in Button(a.capitalized, role: a == "start" ? nil : .destructive) { Task { if await store.perform({ try await $0.run("POST", "external/\(s.id)/power", ["signal": a]) }) { store.toast = "Sent" } } } } }
                }
                if s.capabilities.command, store.role >= .admin {
                    Section("Console") {
                        TextField("Minecraft command", text: $command).font(.body.monospaced()).autocorrectionDisabled().textInputAutocapitalization(.never).onSubmit {
                            struct R: Decodable { var output: String? }
                            Task { await store.perform { let r: R = try await $0.send("POST", "external/\(s.id)/command", ["command": command]); output = r.output ?? "Sent. The panel doesn't return output."; command = "" } }
                        }
                        if !output.isEmpty { Text(output).font(.footnote.monospaced()).textSelection(.enabled) }
                    }
                }
                Section {
                    if store.role >= .admin { Button("Remove Connection", role: .destructive) { removing = true } }
                } footer: { Text("The map, live player positions and backups need the hosting engine to run next to the server, so they aren't available here.") }
            }
        }
        .navigationTitle(server.name)
        .confirmationDialog("Remove this connection?", isPresented: $removing, titleVisibility: .visible) {
            Button("Remove", role: .destructive) { Task { if await store.perform({ try await $0.run("DELETE", "external/\(server.id)") }) { changed(); dismiss() } } }
        } message: { Text("The server itself isn't touched.") }
    }
}
struct AddExternalView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    var added: () -> Void
    @State private var f = ["name": "", "address": "", "rcon_host": "", "rcon_password": "", "panel_url": "", "panel_server": "", "panel_key": ""]
    @State private var rconPort = ""
    var body: some View {
        NavigationStack {
            Form {
                Section { field("Name", "name"); field("Address, for example play.example.com", "address") }
                Section {
                    field("Panel address (https)", "panel_url"); field("Server ID", "panel_server"); SecureField("API key", text: bind("panel_key"))
                } header: { Text("Hosting panel (optional)") } footer: { Text("For Pterodactyl-compatible panels. Adds power control and commands.") }
                Section {
                    field("RCON host", "rcon_host"); TextField("RCON port", text: $rconPort).keyboardType(.numberPad); SecureField("RCON password", text: bind("rcon_password"))
                } header: { Text("RCON (optional)") } footer: { Text("RCON isn't encrypted, so only addresses on your own network or VPN are accepted.") }
            }
            .navigationTitle("Add Server").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel", systemImage: "xmark") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Add") { add() }.disabled(f["name"]!.isEmpty || f["address"]!.isEmpty) }
            }
        }
    }
    private func bind(_ k: String) -> Binding<String> { Binding(get: { f[k] ?? "" }, set: { f[k] = $0 }) }
    private func field(_ t: String, _ k: String) -> some View { TextField(t, text: bind(k)).autocorrectionDisabled().textInputAutocapitalization(.never) }
    private func add() {
        struct B: Encodable { var name, address, rconHost: String; var rconPort: Int; var rconPassword, panelUrl, panelServer, panelKey: String }
        let b = B(name: f["name"]!, address: f["address"]!, rconHost: f["rcon_host"]!, rconPort: Int(rconPort) ?? 0, rconPassword: f["rcon_password"]!, panelUrl: f["panel_url"]!, panelServer: f["panel_server"]!, panelKey: f["panel_key"]!)
        Task { if await store.perform({ let _: ExternalServer = try await $0.send("POST", "external", b) }) { added(); dismiss() } }
    }
}
