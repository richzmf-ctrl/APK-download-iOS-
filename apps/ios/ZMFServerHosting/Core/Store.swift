import Foundation
import Observation
import SwiftUI
import UserNotifications

/// App state: one paired engine, kept current over its WebSocket.
// NOTE: Xcode 26.3 and older can free the wrong pointer when an object with an (implicitly) main-actor
// deinit is released, which crashes the app. Every class here therefore declares a nonisolated one.
@Observable final class Store {
    nonisolated deinit {}
    enum Link: Equatable { case connecting, online, offline(String) }

    private(set) var api: API?
    private(set) var link = Link.connecting
    private(set) var status: EngineStatus?
    private(set) var events: [EngineEvent] = []
    var consoles: [String: [ConsoleLine]] = [:]
    var positions: [String: [String: PlayerPosition]] = [:]
    var history: [String: [Metrics]] = [:]
    /// Bumped when a map tile changes, so open maps reload just that tile.
    var tileChange: (server: String, tile: Push.Tile)?
    var toast: String?

    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var refreshing: Task<Void, Never>?

    var servers: [Server] { status?.servers.filter { !$0.config.archived } ?? [] }
    var archived: [Server] { status?.servers.filter(\.config.archived) ?? [] }
    var role: Role { api?.connection.role ?? .readonly }
    func server(_ id: String) -> Server? { status?.servers.first { $0.id == id } }

    init() { if let c = Keychain.load() { api = API(c) } }

    // MARK: Connection

    func pair(_ l: PairLink) async throws {
        let c = try await API.pair(l, device: UIDevice.current.name)
        let saved = Keychain.save(c)
        api = API(c)
        start()
        if !saved { toast = "This iPhone couldn't save the pairing, so you'll have to pair again after closing the app. Reinstalling the app with a valid signature usually fixes this." }
        #if DEBUG
        // Automated screenshots pair through a launch argument; a system prompt would cover them.
        if UserDefaults.standard.string(forKey: "pairURL") != nil { return }
        #endif
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
    }

    /// Remove this device from the engine, then forget it locally even if the engine is unreachable.
    func signOut() async {
        if let a = api { try? await a.run("DELETE", "devices/\(a.connection.deviceId)") }
        forget()
    }
    private func forget() {
        stop()
        Keychain.save(nil)
        (api, status, events, consoles, positions, history) = (nil, nil, [], [:], [:], [:])
        UserDefaults.standard.removeObject(forKey: "lastSeq")
    }

    func start() {
        guard loop == nil, api != nil else { return }
        loop = Task { [weak self] in
            var wait = 1.0
            while !Task.isCancelled {
                guard let self, let api = self.api else { return }
                if self.status == nil { self.link = .connecting }
                let task = api.socket()
                do {
                    try await self.reload()
                    task.resume()
                    self.link = .online
                    wait = 1
                    while !Task.isCancelled {
                        if case .string(let s) = try await task.receive(), let p = try? API.decoder.decode(Push.self, from: Data(s.utf8)) { self.apply(p) }
                    }
                } catch {
                    if Task.isCancelled { break }
                    if (error as? APIError)?.status == 401 {
                        self.forget()
                        self.toast = "This device is no longer paired with the engine."
                        return
                    }
                    self.link = .offline(Self.explain(error))
                }
                task.cancel(with: .goingAway, reason: nil)
                try? await Task.sleep(for: .seconds(wait))
                wait = min(wait * 2, 15)
            }
        }
    }
    func stop() {
        loop?.cancel()
        loop = nil
    }
    func retry() { stop(); start() }

    static func explain(_ e: Error) -> String {
        guard let u = e as? URLError else { return e.localizedDescription }
        return switch u.code {
        case .cancelled, .serverCertificateUntrusted, .userCancelledAuthentication: "The engine's certificate changed. Pair again if you reinstalled it."
        case .notConnectedToInternet: "This iPhone is offline."
        case .timedOut, .cannotConnectToHost, .cannotFindHost, .networkConnectionLost: "The hosting engine can't be reached. Check that the computer is on, and that you are on the same network or VPN."
        default: u.localizedDescription
        }
    }

    func reload() async throws {
        guard let api else { return }
        let s: EngineStatus = try await api.get("status")
        status = s
        events = try await api.get("events", ["limit": "200"])
        if let last = events.first?.seq { UserDefaults.standard.set(last, forKey: "lastSeq") }
        // Rows held from before a disconnect may have gaps.
        for id in consoles.keys { await loadConsole(id) }
    }
    /// Coalesces bursts of change notices into one request.
    func reloadSoon() {
        guard refreshing == nil else { return }
        refreshing = Task {
            try? await Task.sleep(for: .milliseconds(300))
            refreshing = nil
            try? await reload()
        }
    }
    func loadConsole(_ id: String) async {
        guard let api, role >= .moderator else { return }
        if let l: [ConsoleLine] = try? await api.get("servers/\(id)/console") { consoles[id] = l }
    }

    // MARK: Live updates

    private func edit(_ id: String?, _ f: (inout Server) -> Void) {
        guard let i = status?.servers.firstIndex(where: { $0.id == id }) else { return }
        f(&status!.servers[i])
    }

    private func apply(_ p: Push) {
        switch p.type {
        case "status":
            guard let st = p.state else { return }
            edit(p.serverId) {
                $0.state = st
                if !st.active { $0.players = []; $0.metrics = nil }
                if st != .installing { $0.progress = nil }
            }
            if let id = p.serverId, !st.active { positions[id] = nil }
            status?.active = status?.servers.filter(\.state.active).count ?? 0
            // Errors and version changes come with the full record.
            reloadSoon()
        case "progress":
            edit(p.serverId) { $0.progress = Progress(message: p.message ?? "", fraction: p.fraction) }
        case "metrics":
            guard let m = p.metrics, let id = p.serverId else { return }
            edit(id) { $0.metrics = m }
            history[id, default: []].append(m)
            if history[id]!.count > 720 { history[id]!.removeFirst() }
        case "host":
            if let h = p.host { status?.host = h }
        case "players":
            edit(p.serverId) { $0.players = p.players ?? [] }
            status?.players = status?.servers.reduce(0) { $0 + $1.players.count } ?? 0
            if let id = p.serverId { positions[id] = positions[id]?.filter { n, _ in p.players?.contains { $0.name == n } == true } }
        case "position":
            if let id = p.serverId, let q = p.player { positions[id, default: [:]][q.name] = q }
        case "console":
            guard let id = p.serverId, let l = p.line, consoles[id] != nil else { return }
            consoles[id]!.append(l)
            if consoles[id]!.count > 3000 { consoles[id]!.removeFirst(500) }
        case "event":
            guard let e = p.event else { return }
            events.insert(e, at: 0)
            UserDefaults.standard.set(e.seq, forKey: "lastSeq")
            Haptics.play(e.urgent ? .error : .success)
        case "map":
            if let id = p.serverId, let t = p.tile { tileChange = (id, t) }
        case "server_changed", "resync":
            reloadSoon()
        default: break
        }
    }

    // MARK: Actions

    /// Run something the user asked for; show the engine's own explanation if it fails.
    @discardableResult func perform(_ f: (API) async throws -> Void) async -> Bool {
        guard let api else { return false }
        do {
            try await f(api)
            Haptics.play(.success)
            return true
        } catch {
            toast = Self.explain(error)
            Haptics.play(.error)
            return false
        }
    }
    func action(_ id: String, _ a: String) async {
        await perform { try await $0.run("POST", "servers/\(id)/action", ["action": a]) }
        reloadSoon()
    }

    /// Background refresh: turn alerts the engine kept for us into local notifications.
    static func fetchAlerts() async {
        guard let c = Keychain.load() else { return }
        let last = UserDefaults.standard.integer(forKey: "lastSeq")
        guard let new: [EngineEvent] = try? await API(c).get("events", ["after": "\(last)", "limit": "20"]), !new.isEmpty else { return }
        UserDefaults.standard.set(new[0].seq, forKey: "lastSeq")
        guard last > 0 else { return }
        for e in new.reversed() {
            let n = UNMutableNotificationContent()
            (n.title, n.body, n.sound) = (e.title, e.body, e.urgent ? .default : nil)
            n.threadIdentifier = e.serverId ?? "engine"
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "event-\(e.seq)", content: n, trigger: nil))
        }
    }
}

enum Haptics {
    static func play(_ t: UINotificationFeedbackGenerator.FeedbackType) { UINotificationFeedbackGenerator().notificationOccurred(t) }
    static func tap() { UIImpactFeedbackGenerator(style: .light).impactOccurred() }
}
