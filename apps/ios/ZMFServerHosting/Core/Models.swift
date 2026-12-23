import Foundation

// Wire types of the hosting engine. Keys are snake_case and converted by the decoder.

enum Role: String, Codable, CaseIterable, Comparable {
    case readonly, moderator, admin, owner
    private var rank: Int { Self.allCases.firstIndex(of: self)! }
    static func < (a: Role, b: Role) -> Bool { a.rank < b.rank }
    var title: String { self == .readonly ? "Read-only" : rawValue.capitalized }
}

enum Software: String, Codable, CaseIterable, Identifiable {
    case vanilla, paper, purpur, spigot, fabric, forge, neoforge, quilt, custom
    var id: String { rawValue }
    var title: String { self == .neoforge ? "NeoForge" : rawValue.capitalized }
    var detail: String {
        switch self {
        case .vanilla: "Mojang's official server"
        case .paper: "Fast, with plugins"
        case .purpur: "Paper with more gameplay options"
        case .spigot: "Compiled on your computer. Takes several minutes"
        case .fabric: "Lightweight mods"
        case .forge: "The classic mod platform"
        case .neoforge: "Modern successor to Forge"
        case .quilt: "Fabric-compatible mods"
        case .custom: "Your own server JAR"
        }
    }
    var contentName: String? {
        switch self {
        case .paper, .purpur, .spigot: "Plugins"
        case .fabric, .forge, .neoforge, .quilt: "Mods"
        case .vanilla, .custom: nil
        }
    }
}

enum ServerState: String, Codable {
    case installing, installfailed, stopped, starting, running, stopping, crashed
    var title: String {
        switch self {
        case .installing: "Installing"
        case .installfailed: "Installation failed"
        case .stopped: "Offline"
        case .starting: "Starting"
        case .running: "Online"
        case .stopping: "Stopping"
        case .crashed: "Crashed"
        }
    }
    var active: Bool { self == .starting || self == .running || self == .stopping }
    var busy: Bool { self == .starting || self == .stopping || self == .installing }
}

struct Resources: Codable, Equatable {
    var minHeapMb = 1024
    var maxHeapMb = 4096
    var cpuPriority = "normal"
    var cpuLimit = 0
    var storageBudgetMb = 0
    var preset = "balanced"
    var extraJvmArgs: [String] = []
}

struct Automation: Codable, Equatable {
    var autoStart = false
    var restartOnCrash = true
    var dailyRestart = ""
    var backupIntervalHours = 24
    var backupKeep = 7
    var backupCopyTo = ""
}

struct MapSettings: Codable, Equatable {
    var enabled = true
    var playerPollSecs = 3
    var regionScanSecs = 10
    var cacheLimitMb = 1024
    var trackingMinRole = Role.admin
    var hiddenPlayers: [String] = []
}

struct ServerConfig: Codable, Equatable {
    var id: String
    var name: String
    var description: String
    var category: String
    var `public`: Bool
    var software: Software
    var mcVersion: String
    var loaderVersion: String?
    var port: Int
    var resources: Resources
    var automation: Automation
    var map: MapSettings
    var publicAddress: String
    var javaMajor: Int
    var archived: Bool
}

struct OnlinePlayer: Codable, Equatable, Identifiable {
    var name: String
    var uuid: String?
    var since: Int
    var id: String { name }
}

struct Metrics: Codable, Equatable, Identifiable {
    var time: Int
    var cpuPercent: Double?
    var rssMb: Int?
    var heapMaxMb: Int?
    var uptimeSecs: Int?
    var players: Int?
    var tps: Double?
    var mspt: Double?
    var diskMb: Int?
    var id: Int { time }
    var date: Date { Date(timeIntervalSince1970: TimeInterval(time)) }
}

struct Progress: Codable, Equatable {
    var message: String
    var fraction: Double?
}

struct Server: Codable, Equatable, Identifiable {
    var config: ServerConfig
    var state: ServerState
    var error: String?
    var hasIcon: Bool
    var progress: Progress?
    var metrics: Metrics?
    var diskMb: Int?
    var players: [OnlinePlayer]
    var livePositions: Bool
    var id: String { config.id }
}

struct HostStats: Codable, Equatable {
    var cpuPercent: Double
    var cpuName: String
    var cpus: Int
    var ramTotalMb: Int
    var ramUsedMb: Int
    var ramAvailableMb: Int
    var diskTotalMb: Int
    var diskFreeMb: Int
    var netRx: Int
    var netTx: Int
    var engineCpuPercent: Double
    var engineRssMb: Int
}

struct EngineStatus: Codable, Equatable {
    var engineName: String
    var version: String
    var os: String
    var uptimeSecs: Int
    var host: HostStats
    var servers: [Server]
    var active: Int
    var maxActive: Int
    var players: Int
}

struct EngineEvent: Codable, Equatable, Identifiable {
    var seq: Int
    var time: Int
    var kind: String
    var serverId: String?
    var title: String
    var body: String
    var id: Int { seq }
    var date: Date { Date(timeIntervalSince1970: TimeInterval(time)) }
    var symbol: String {
        switch kind {
        case "server_online": "power.circle.fill"
        case "server_offline": "power.circle"
        case "server_crash": "exclamationmark.octagon.fill"
        case "player_join": "figure.walk.arrival"
        case "player_leave": "figure.walk.departure"
        case "smp_application": "person.crop.circle.badge.questionmark"
        case "backup_complete": "externaldrive.badge.checkmark"
        case "backup_failed": "externaldrive.badge.xmark"
        case "high_ram", "high_cpu": "gauge.with.dots.needle.100percent"
        case "low_storage": "internaldrive"
        case "minecraft_update": "arrow.down.circle"
        case "scheduled_restart": "clock.arrow.circlepath"
        default: "bell"
        }
    }
    var urgent: Bool { ["server_crash", "backup_failed", "low_storage", "high_ram", "high_cpu"].contains(kind) }
    /// Every kind the engine sends, for the notification settings.
    static let kinds: [(String, String)] = [
        ("server_online", "Server online"), ("server_offline", "Server offline"), ("server_crash", "Unexpected crashes"),
        ("player_join", "Player joins"), ("player_leave", "Player leaves"), ("smp_application", "SMP applications"),
        ("backup_complete", "Backup finished"), ("backup_failed", "Backup failed"), ("high_ram", "High memory use"),
        ("high_cpu", "High processor use"), ("low_storage", "Low storage"), ("minecraft_update", "New Minecraft versions"),
        ("scheduled_restart", "Scheduled restarts"), ("device_paired", "New paired devices"),
    ]
}

struct ConsoleLine: Codable, Equatable, Identifiable {
    var n: Int
    var time: Int
    var level: String
    var text: String
    var id: Int { n }
}

struct GameVersion: Codable, Identifiable, Hashable {
    var id: String
    var kind: String
    var released: String
}
struct LoaderVersion: Codable, Identifiable, Hashable {
    var id: String
    var stable: Bool
}

struct PlayerPosition: Codable, Equatable, Identifiable {
    var name: String
    var uuid: String?
    var x, y, z: Double
    var yaw: Double?
    var dimension: String
    var online: Bool
    var updated: Int
    var accuracy: String
    var id: String { name }
    var live: Bool { accuracy == "live" }
    var date: Date { Date(milliseconds: updated) }
}

struct PlayerRecord: Codable, Identifiable, Equatable {
    var name: String
    var uuid: String?
    var online: Bool
    var whitelisted: Bool
    var op: Bool
    var banned: Bool
    var since: Int?
    var lastJoined: Int?
    var trackedSecs: Int?
    var id: String { name }
}

struct ItemStack: Codable, Identifiable {
    var slot: Int?
    var id: String?
    var count: Int?
}
struct PlayerDetail: Codable {
    struct Session: Codable { var joined: Int; var left: Int? }
    struct Spot: Codable { var x, y, z: Double; var dimension: String }
    var health: Double?
    var food: Double?
    var xpLevel: Double?
    var inventory: [ItemStack]?
    var enderChest: [ItemStack]?
    var lastPosition: Spot?
    var dataSaved: Int?
    var deaths: Int?
    var playTicks: Int?
    var mobKills: Int?
    var advancements: [String]?
    var sessions: [Session]?
}

struct Backup: Codable, Identifiable {
    var id: String
    var createdAt: String
    var reason: String
    var note: String
    var mcVersion: String
    var files: Int
    var bytes: Int
}

struct FileEntry: Codable, Identifiable, Hashable {
    var name: String
    var dir: Bool
    var size: Int
    var modified: Int
    var id: String { name }
}

struct ContentHit: Codable, Identifiable, Hashable {
    var provider: String
    var id: String
    var title: String
    var description: String
    var author: String
    var icon: String?
    var downloads: Int
    var categories: [String]
    var clientSide: String
    var serverSide: String
}
struct ContentRelease: Codable, Identifiable, Hashable {
    var id: String
    var name: String
    var channel: String
    var date: String
    var gameVersions: [String]
    var loaders: [String]
    var fileName: String
    var url: String?
}
struct InstalledContent: Codable, Identifiable, Hashable {
    var file: String
    var enabled: Bool
    var size: Int
    var title: String
    var release: String?
    var provider: String?
    var project: String?
    var id: String { file }
}
struct ContentUpdate: Codable, Identifiable {
    var provider: String
    var project: String
    var title: String
    var current: String
    var release: String
    var latest: String
    var id: String { provider + project }
}

struct MapDimension: Codable, Identifiable, Hashable {
    var key: String
    var id: String
    var name: String
    var world: String
    var regions: Int
    var pending: Int
    var chunks: Int
    /// [minX, minZ, maxX, maxZ]
    var bounds: [Int]?
    var lastRender: Int?
}
struct MapInfo: Codable {
    struct World: Codable {
        var spawn: [Int]?
        var borderCenter: [Double]?
        var borderSize: Double?
        var version: String?
    }
    var dimensions: [MapDimension]
    var world: World
    var maxZoom: Int
    var enabled: Bool
    var unknownBlocks: [String]
    var canTrack: Bool
}
struct Waypoint: Codable, Identifiable, Equatable {
    var id = UUID().uuidString
    var name: String
    var x, y, z: Double
    var dimension: String
    var color = ""
}

struct NetworkInfo: Codable {
    struct Ping: Codable { var version: String; var online: Int; var max: Int; var motd: String }
    var port: Int
    var lan: [String]
    var publicAddress: String
    var listening: Ping?
}
struct NetworkCheck: Codable {
    var address: String
    var publicIp: String?
    var reachable: Bool?
    var error: String?
    var srv: String?
}

struct JoinForm: Codable, Equatable {
    var token = ""
    var open = false
    var title = ""
    var intro = ""
    var rules = ""
    var questions: [String] = []
    var staffOpen = false
    var socialRequirement = ""
}
struct FormState: Codable {
    var form: JoinForm
    var listenerEnabled: Bool
    var port: Int
}
struct JoinApplication: Codable, Identifiable {
    struct Answer: Codable { var question: String; var answer: String }
    var id: String
    var created: Int
    var status: String
    var player: String
    var kind: String
    var answers: [Answer]
    var social: String
}

struct Device: Codable, Identifiable {
    var id: String
    var name: String
    var role: Role
    var lastSeen: Int
}
struct AuditEntry: Codable, Identifiable {
    var seq: Int
    var time: Int
    var actor: String
    var role: String
    var action: String
    var status: Int
    var detail: String
    var id: Int { seq }
}
struct PairingOffer: Codable {
    var code: String
    var fingerprint: String
    var port: Int
    var addresses: [String]
}
struct EngineSettings: Codable {
    var engineName: String
    var resumeServers: Bool
    var communityEnabled: Bool
    var communityPort: Int
    var curseforgeConfigured: Bool
    var muted: [String]
}

struct ExternalServer: Codable, Identifiable {
    struct Capabilities: Codable { var status, command, power, resources, map: Bool }
    struct Ping: Codable { var version: String; var online: Int; var max: Int; var motd: String; var latencyMs: Int; var sample: [String] }
    var id: String
    var name: String
    var address: String
    var capabilities: Capabilities
    var status: Ping?
    var statusError: String?
    var panelError: String?
}

/// Anything pushed over the WebSocket. Only the fields for its `type` are present.
struct Push: Codable {
    var type: String
    var serverId: String?
    var state: ServerState?
    var line: ConsoleLine?
    var metrics: Metrics?
    var host: HostStats?
    var players: [OnlinePlayer]?
    var player: PlayerPosition?
    var event: EngineEvent?
    var message: String?
    var fraction: Double?
    var tile: Tile?
    var deviceId: String?
    struct Tile: Codable { var dim: String; var x: Int; var z: Int; var chunks: Int }
}

/// The pairing QR code: `zmfhosting://pair?host=…&port=…&code=…&fp=…`.
struct PairLink: Equatable {
    var host: String
    var port: Int
    var code: String
    var fingerprint: String

    init(host: String, port: Int, code: String, fingerprint: String) {
        (self.host, self.port, self.code, self.fingerprint) = (host, port, code, fingerprint)
    }
    init?(_ string: String) {
        guard let c = URLComponents(string: string), c.scheme == "zmfhosting", c.host == "pair" else { return nil }
        let q = Dictionary((c.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        guard let host = q["host"], !host.isEmpty, let port = Int(q["port"] ?? ""), (1...65535).contains(port), let code = q["code"], let fp = q["fp"]?.lowercased(),
              fp.count == 64, fp.allSatisfy(\.isHexDigit) else { return nil }
        self.init(host: host, port: port, code: code, fingerprint: fp)
    }
}

/// File times (terrain, player data, positions) arrive in milliseconds; everything else in seconds.
nonisolated extension Date {
    init(milliseconds: Int) { self.init(timeIntervalSince1970: Double(milliseconds) / 1000) }
}
