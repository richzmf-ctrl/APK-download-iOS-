import SwiftUI
import UniformTypeIdentifiers

/// What the wizard collects; mirrors the engine's CreateServer request.
struct NewServer: Encodable {
    var name = ""
    var description = ""
    var category = "Survival"
    var `public` = false
    var software = Software.vanilla
    var mcVersion = ""
    var loaderVersion: String?
    var port = 0
    var resources = Resources()
    var acceptEula = false
    var properties: [String: String] = [:]
    var gamerules: [String: String] = [:]
    var worldBorder: Int?
    var publicAddress = ""
    var startAfterInstall = true
}

struct CreateServerView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var step = 0
    @State private var new = NewServer()
    @State private var world = World()
    @State private var versions: [GameVersion] = []
    @State private var loaders: [LoaderVersion] = []
    @State private var snapshots = false
    @State private var loadError: String?
    @State private var busy = false
    @State private var importing = false

    struct World {
        var seed = "", type = "normal", file: URL?
        var gamemode = "survival", difficulty = "normal", hardcore = false, pvp = true, whitelist = true, commandBlocks = false
        var slots = 20, online = true, view = 10, simulation = 8, spawnProtection = 16, border = ""
        var keepInventory = false, daylight = true, weather = true, griefing = true, mobs = true
    }
    private let titles = ["Name", "Software", "World", "Gameplay", "Hardware", "Review"]

    var body: some View {
        NavigationStack {
            Form {
                switch step {
                case 0: identity
                case 1: software
                case 2: worldStep
                case 3: gameplay
                case 4: hardware
                default: review
                }
            }
            .navigationTitle(titles[step])
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    if step == 0 { Button("Cancel", systemImage: "xmark") { dismiss() } } else { Button("Back", systemImage: "chevron.left") { withAnimation { step -= 1 } } }
                }
                ToolbarItem(placement: .principal) {
                    VStack(spacing: 2) { Text(titles[step]).font(.headline); Text("Step \(step + 1) of \(titles.count)").font(.caption).foregroundStyle(.secondary) }
                }
                ToolbarItem(placement: .confirmationAction) {
                    if step < titles.count - 1 { Button("Next") { withAnimation { step += 1 } }.disabled(!ready) } else { Button("Create") { create() }.disabled(!new.acceptEula || busy) }
                }
            }
            .interactiveDismissDisabled(step > 0)
            .fileImporter(isPresented: $importing, allowedContentTypes: [.zip]) { world.file = try? $0.get() }
        }
    }
    private var ready: Bool {
        switch step {
        case 0: !new.name.trimmingCharacters(in: .whitespaces).isEmpty
        case 1: !new.mcVersion.isEmpty
        default: true
        }
    }

    private var identity: some View {
        Section {
            TextField("Server name", text: $new.name)
            TextField("Description", text: $new.description, axis: .vertical)
            Picker("Category", selection: $new.category) { ForEach(["Survival", "Creative", "Modded", "Minigames", "Adventure", "Other"], id: \.self) { Text($0) } }
            Toggle("Public server", isOn: $new.public)
        } footer: { Text(new.public ? "The whitelist starts switched off. Anyone with the address can join." : "Only players you add to the whitelist can join.") }
        .onChange(of: new.public) { world.whitelist = !new.public }
    }

    private var software: some View {
        Group {
            Section {
                Picker("Software", selection: $new.software) { ForEach(Software.allCases) { s in VStack(alignment: .leading) { Text(s.title); Text(s.detail).font(.footnote).foregroundStyle(.secondary) }.tag(s) } }
                    .pickerStyle(.inline).labelsHidden()
            }
            Section {
                if let loadError { Text(loadError).foregroundStyle(.red); Button("Try Again") { Task { await loadVersions() } } }
                else if versions.isEmpty { ProgressView() }
                else {
                    Picker("Minecraft version", selection: $new.mcVersion) { ForEach(versions) { Text($0.kind == "release" ? $0.id : "\($0.id) (snapshot)").tag($0.id) } }.pickerStyle(.navigationLink)
                    if !loaders.isEmpty {
                        Picker(new.software == .paper || new.software == .purpur ? "Build" : "Loader version", selection: $new.loaderVersion) {
                            Text("Recommended").tag(String?.none)
                            ForEach(loaders) { Text($0.stable ? $0.id : "\($0.id) (beta)").tag(String?.some($0.id)) }
                        }.pickerStyle(.navigationLink)
                    }
                    Toggle("Include snapshots", isOn: $snapshots)
                }
            } header: { Text("Version") } footer: { Text("Only combinations that \(new.software.title) really publishes are listed.") }
        }
        .task(id: "\(new.software)\(snapshots)") { await loadVersions() }
        .task(id: "\(new.software)\(new.mcVersion)") {
            loaders = []
            guard !new.mcVersion.isEmpty, let api = store.api else { return }
            loaders = (try? await api.get("loaders", ["software": new.software.rawValue, "version": new.mcVersion])) ?? []
        }
    }
    private func loadVersions() async {
        guard let api = store.api else { return }
        (versions, loadError, new.loaderVersion) = ([], nil, nil)
        do {
            let v: [GameVersion] = try await api.get("versions", ["software": new.software.rawValue, "snapshots": snapshots ? "true" : "false"])
            versions = v
            if !v.contains(where: { $0.id == new.mcVersion }) { new.mcVersion = v.first { $0.kind == "release" }?.id ?? v.first?.id ?? "" }
        } catch where !Task.isCancelled { loadError = Store.explain(error) } catch {}
    }

    private var worldStep: some View {
        Group {
            Section {
                if let f = world.file {
                    LabeledContent("Importing", value: f.lastPathComponent)
                    Button("Generate a New World Instead", role: .destructive) { world.file = nil }
                } else {
                    TextField("Seed (random if empty)", text: $world.seed).autocorrectionDisabled().textInputAutocapitalization(.never)
                    Picker("World type", selection: $world.type) {
                        Text("Default").tag("normal"); Text("Superflat").tag("flat"); Text("Large biomes").tag("large_biomes"); Text("Amplified").tag("amplified")
                    }
                }
            } footer: { if world.type == "amplified" { Text("Amplified worlds need noticeably more processor time and memory.") } }
            if world.file == nil {
                Section { Button("Import a World (ZIP)", systemImage: "square.and.arrow.down") { importing = true } } footer: { Text("The world must come from the same or an older Minecraft version. It is uploaded once the server is installed.") }
            }
        }
    }

    private var gameplay: some View {
        Group {
            Section {
                Picker("Game mode", selection: $world.gamemode) { ForEach(["survival", "creative", "adventure", "spectator"], id: \.self) { Text($0.capitalized) } }
                Picker("Difficulty", selection: $world.difficulty) { ForEach(["peaceful", "easy", "normal", "hard"], id: \.self) { Text($0.capitalized) } }
                Toggle("Hardcore", isOn: $world.hardcore)
                Toggle("Player versus player", isOn: $world.pvp)
                Toggle("Command blocks", isOn: $world.commandBlocks)
            }
            Section {
                Toggle("Whitelist", isOn: $world.whitelist)
                Toggle("Online Mode", isOn: $world.online)
                Stepper("Player slots: \(world.slots)", value: $world.slots, in: 1...200)
            } footer: { Text((world.online ? "" : "With online mode off, Minecraft accounts aren't checked: anyone can join under any name, even past the whitelist. ") + "Slots are a limit, not a promise. How many players your computer can carry depends on its hardware.") }
            Section("World") {
                Stepper("View distance: \(world.view) chunks", value: $world.view, in: 3...32)
                Stepper("Simulation distance: \(world.simulation) chunks", value: $world.simulation, in: 3...32)
                Stepper("Spawn protection: \(world.spawnProtection) blocks", value: $world.spawnProtection, in: 0...64)
                TextField("World border width in blocks (optional)", text: $world.border).keyboardType(.numberPad)
            }
            Section("Game rules") {
                Toggle("Keep inventory after death", isOn: $world.keepInventory)
                Toggle("Day and night cycle", isOn: $world.daylight)
                Toggle("Weather changes", isOn: $world.weather)
                Toggle("Mobs change the terrain", isOn: $world.griefing)
                Toggle("Mobs spawn", isOn: $world.mobs)
            }
        }
    }

    private var hardware: some View {
        Group {
            ResourcesForm(resources: $new.resources, host: store.status?.host)
            Section {
                TextField("Port (automatic if empty)", text: Binding(get: { new.port == 0 ? "" : "\(new.port)" }, set: { new.port = Int($0) ?? 0 })).keyboardType(.numberPad)
                TextField("Existing domain or tunnel address (optional)", text: $new.publicAddress).autocorrectionDisabled().textInputAutocapitalization(.never).keyboardType(.URL)
            } header: { Text("Connection") } footer: { Text("Players on your network can connect right away. The server's Connect page explains how to invite friends from elsewhere.") }
        }
    }

    private var review: some View {
        Group {
            Section {
                LabeledContent("Name", value: new.name)
                LabeledContent("Software", value: "\(new.software.title) \(new.mcVersion)")
                LabeledContent("World", value: world.file?.lastPathComponent ?? (world.seed.isEmpty ? "New, random seed" : "Seed \(world.seed)"))
                LabeledContent("Memory", value: megabytes(new.resources.maxHeapMb))
            }
            if new.software == .custom { Section { Text("After creating the server, upload your files in its file manager. The engine starts “server.jar”.") } }
            Section {
                Link("Read the Minecraft EULA", destination: URL(string: "https://aka.ms/MinecraftEULA")!)
                Toggle("I accept the Minecraft EULA", isOn: $new.acceptEula)
                if new.software != .custom { Toggle("Start when installed", isOn: $new.startAfterInstall).disabled(world.file != nil) }
            } footer: { Text("Mojang requires every server owner to accept its End User License Agreement.") }
            if busy { ProgressView() }
        }
    }

    private func create() {
        var r = new
        r.name = r.name.trimmingCharacters(in: .whitespaces)
        r.properties = [
            "gamemode": world.gamemode, "difficulty": world.difficulty, "hardcore": "\(world.hardcore)", "pvp": "\(world.pvp)", "white-list": "\(world.whitelist)", "enforce-whitelist": "\(world.whitelist)",
            "enable-command-block": "\(world.commandBlocks)", "max-players": "\(world.slots)", "online-mode": "\(world.online)", "view-distance": "\(world.view)", "simulation-distance": "\(world.simulation)", "spawn-protection": "\(world.spawnProtection)", "level-type": world.type,
        ]
        if !world.seed.isEmpty { r.properties["level-seed"] = world.seed }
        if !new.description.isEmpty { r.properties["motd"] = String(new.description.replacingOccurrences(of: "\n", with: " ").prefix(200)) }
        r.gamerules = ["keepInventory": "\(world.keepInventory)", "doDaylightCycle": "\(world.daylight)", "doWeatherCycle": "\(world.weather)", "mobGriefing": "\(world.griefing)", "doMobSpawning": "\(world.mobs)"]
        r.worldBorder = Int(world.border)
        if world.file != nil || new.software == .custom { r.startAfterInstall = false }
        busy = true
        Task {
            defer { busy = false }
            var made: Server?
            guard await store.perform({ made = try await $0.send("POST", "servers", r) }) else { return }
            store.reloadSoon()
            dismiss()
            if let f = world.file, let id = made?.id { await importWorld(f, id) }
        }
    }
    /// The world can only be uploaded after installation has finished.
    private func importWorld(_ f: URL, _ id: String) async {
        while store.server(id).map({ $0.state == .installing }) ?? true {
            try? await Task.sleep(for: .seconds(1))
            if store.api == nil { return }
        }
        guard store.server(id)?.state == .stopped else { return }
        store.toast = "Uploading \(f.lastPathComponent)…"
        if await store.perform({ _ = try await $0.upload("POST", "servers/\(id)/world", file: f) }) {
            store.toast = "World imported."
            if new.startAfterInstall { await store.action(id, "start") }
        }
    }
}

struct ResourcesForm: View {
    @Binding var resources: Resources
    var host: HostStats?
    private let presets: [(String, String, Int)] = [("ultralight", "Ultra lightweight", 1024), ("lowend", "Low-end computer", 2048), ("balanced", "Balanced", 4096), ("performance", "High performance", 6144), ("custom", "Custom", 0)]
    private var limit: Double { Double(max(4096, (host?.ramTotalMb ?? 16384) / 1024 * 1024)) }
    private var heap: Binding<Double> {
        Binding {
            Double(resources.maxHeapMb)
        } set: { v in
            let mb = Int(v)
            resources.maxHeapMb = mb
            resources.minHeapMb = min(resources.minHeapMb, mb)
            if !presets.contains(where: { $0.0 == resources.preset && $0.2 == mb }) { resources.preset = "custom" }
        }
    }

    var body: some View {
        Section {
            Picker("Preset", selection: $resources.preset) { ForEach(presets, id: \.0) { Text($0.1).tag($0.0) } }
                .onChange(of: resources.preset) { _, p in
                    if let mb = presets.first(where: { $0.0 == p })?.2, mb > 0 { (resources.maxHeapMb, resources.minHeapMb) = (mb, min(mb, 1024)) }
                }
            VStack(alignment: .leading) {
                LabeledContent("Memory limit", value: megabytes(resources.maxHeapMb))
                Slider(value: heap, in: 1024...limit, step: 512) { Text("Memory limit") }
            }
            Picker("Processor priority", selection: $resources.cpuPriority) { Text("Low").tag("low"); Text("Normal").tag("normal"); Text("High").tag("high") }
            Picker("Processor threads", selection: $resources.cpuLimit) { Text("No limit").tag(0); ForEach(1...max(host?.cpus ?? 8, 1), id: \.self) { Text("\($0)").tag($0) } }
            Picker("Storage budget", selection: $resources.storageBudgetMb) { Text("None").tag(0); ForEach([5, 10, 25, 50, 100], id: \.self) { Text("\($0) GB").tag($0 * 1024) } }
        } header: { Text("Hardware") } footer: {
            if let host { Text("\(megabytes(host.ramAvailableMb)) of \(megabytes(host.ramTotalMb)) memory is free on the hosting computer. The engine refuses to start a server that would leave less than 1 GB for Windows.") }
        }
    }
}
