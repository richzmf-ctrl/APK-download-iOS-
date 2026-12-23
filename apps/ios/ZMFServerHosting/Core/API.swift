import CryptoKit
import Foundation
import Security

/// A paired engine. Stored in the Keychain, on this device only.
struct Connection: Codable, Equatable {
    var host: String
    var port: Int
    var fingerprint: String
    var token: String
    var role: Role
    var engineName: String
    var deviceId: String
}

struct APIError: LocalizedError {
    var status: Int
    var message: String
    var errorDescription: String? { message }
}

/// Accepts exactly one certificate: the one whose SHA-256 was received while pairing.
nonisolated final class Pinning: NSObject, URLSessionDelegate, URLSessionTaskDelegate, @unchecked Sendable {
    let expected: String?
    private let lock = NSLock()
    private var _seen: String?
    var seen: String? { lock.withLock { _seen } }

    init(_ expected: String?) { self.expected = expected }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust,
              let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first
        else { return (.cancelAuthenticationChallenge, nil) }
        let hash = SHA256.hash(data: SecCertificateCopyData(leaf) as Data).map { String(format: "%02x", $0) }.joined()
        lock.withLock { _seen = hash }
        // Without an expectation the connection is always refused; only the fingerprint is noted.
        return hash == expected ? (.useCredential, URLCredential(trust: trust)) : (.cancelAuthenticationChallenge, nil)
    }
}

final class API {
    let connection: Connection
    private let session: URLSession
    let base: URL

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()
    static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }()

    init(_ c: Connection) {
        connection = c
        base = Self.url(c.host, c.port)
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 120
        cfg.timeoutIntervalForResource = 6 * 3600
        cfg.httpMaximumConnectionsPerHost = 8
        session = URLSession(configuration: cfg, delegate: Pinning(c.fingerprint), delegateQueue: nil)
    }
    // See NOTE in Store.swift: main-actor deinits crash on some iOS 26 toolchains.
    nonisolated deinit { session.invalidateAndCancel() }

    static func url(_ host: String, _ port: Int) -> URL {
        let h = host.contains(":") && !host.hasPrefix("[") ? "[\(host)]" : host
        return URL(string: "https://\(h):\(port)/api/v1/") ?? URL(string: "https://invalid.invalid/")!
    }

    // MARK: Pairing

    /// Read the engine's certificate fingerprint without sending anything to it.
    static func fingerprint(host: String, port: Int) async throws -> String {
        let pin = Pinning(nil)
        let s = URLSession(configuration: .ephemeral, delegate: pin, delegateQueue: nil)
        defer { s.invalidateAndCancel() }
        var r = URLRequest(url: url(host, port).appending(path: "info"))
        r.timeoutInterval = 10
        do { _ = try await s.data(for: r) } catch { if pin.seen == nil { throw error } }
        guard let f = pin.seen else { throw APIError(status: 0, message: "No hosting engine answered at this address.") }
        return f
    }

    static func pair(_ l: PairLink, device: String) async throws -> Connection {
        struct Reply: Codable { var token: String; var role: Role; var deviceId: String; var engineName: String }
        var c = Connection(host: l.host, port: l.port, fingerprint: l.fingerprint, token: "", role: .readonly, engineName: "", deviceId: "")
        let r: Reply = try await API(c).send("POST", "pair", ["code": l.code, "device": device])
        (c.token, c.role, c.engineName, c.deviceId) = (r.token, r.role, r.engineName, r.deviceId)
        return c
    }

    // MARK: Requests

    func request(_ method: String, _ path: String, _ query: [String: String] = [:]) -> URLRequest {
        var u = base.appending(path: path)
        if !query.isEmpty {
            // "+" is legal in a query but servers read it as a space.
            var c = URLComponents(url: u, resolvingAgainstBaseURL: false)!
            c.queryItems = query.sorted { $0.key < $1.key }.map { URLQueryItem(name: $0.key, value: $0.value) }
            c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
            u = c.url!
        }
        var r = URLRequest(url: u)
        r.httpMethod = method
        if !connection.token.isEmpty { r.setValue("Bearer \(connection.token)", forHTTPHeaderField: "Authorization") }
        return r
    }

    private func check(_ data: Data?, _ response: URLResponse) throws {
        guard let h = response as? HTTPURLResponse else { return }
        guard h.statusCode >= 400 else { return }
        let m = data.flatMap { try? JSONDecoder().decode([String: String].self, from: $0) }?["error"]
        throw APIError(status: h.statusCode, message: m.map { $0.prefix(1).uppercased() + $0.dropFirst() + "." } ?? "The engine answered with error \(h.statusCode).")
    }

    func raw(_ r: URLRequest) async throws -> (Data, HTTPURLResponse) {
        let (d, resp) = try await session.data(for: r)
        try check(d, resp)
        return (d, resp as! HTTPURLResponse)
    }
    func data(_ path: String, _ query: [String: String] = [:]) async throws -> Data {
        try await raw(request("GET", path, query)).0
    }
    func get<T: Decodable>(_ path: String, _ query: [String: String] = [:]) async throws -> T {
        try Self.decoder.decode(T.self, from: await data(path, query))
    }
    func send<B: Encodable, T: Decodable>(_ method: String, _ path: String, _ body: B, query: [String: String] = [:]) async throws -> T {
        var r = request(method, path, query)
        r.httpBody = try Self.encoder.encode(body)
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        return try Self.decoder.decode(T.self, from: await raw(r).0)
    }
    struct Empty: Codable {}
    func run<B: Encodable>(_ method: String, _ path: String, _ body: B) async throws {
        let _: Empty = try await send(method, path, body)
    }
    func run(_ method: String, _ path: String, _ query: [String: String] = [:]) async throws {
        _ = try await raw(request(method, path, query))
    }
    func upload(_ method: String, _ path: String, _ query: [String: String] = [:], file: URL) async throws -> Data {
        let scoped = file.startAccessingSecurityScopedResource()
        defer { if scoped { file.stopAccessingSecurityScopedResource() } }
        let (d, resp) = try await session.upload(for: request(method, path, query), fromFile: file)
        try check(d, resp)
        return d
    }
    func upload(_ method: String, _ path: String, _ query: [String: String] = [:], data: Data) async throws {
        let (d, resp) = try await session.upload(for: request(method, path, query), from: data)
        try check(d, resp)
    }
    /// Download to a temporary file named `name`, ready for the share sheet.
    func download(_ path: String, _ query: [String: String] = [:], name: String) async throws -> URL {
        let (tmp, resp) = try await session.download(for: request("GET", path, query))
        try check(try? Data(contentsOf: tmp, options: .mappedIfSafe), resp)
        let dir = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let out = dir.appending(path: name.replacingOccurrences(of: "/", with: "-"))
        try FileManager.default.moveItem(at: tmp, to: out)
        return out
    }
    func socket() -> URLSessionWebSocketTask {
        var r = request("GET", "ws")
        r.url = URL(string: r.url!.absoluteString.replacingOccurrences(of: "https://", with: "wss://"))
        return session.webSocketTask(with: r)
    }
}

enum Keychain {
    private static let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "com.zmftechnologies.serverhosting", kSecAttrAccount as String: "engine"]

    static func load() -> Connection? {
        var q = query
        q[kSecReturnData as String] = true
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return try? JSONDecoder().decode(Connection.self, from: d)
    }
    @discardableResult static func save(_ c: Connection?) -> Bool {
        SecItemDelete(query as CFDictionary)
        guard let c, let d = try? JSONEncoder().encode(c) else { return true }
        var q = query
        q[kSecValueData as String] = d
        // Readable by background refresh, never included in backups or synced.
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }
}
