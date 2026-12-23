import XCTest
@testable import ZMFServerHosting

@MainActor final class AppTests: XCTestCase {
    private let fp = String(repeating: "ab", count: 32)

    func testPairLink() {
        let l = PairLink("zmfhosting://pair?host=192.168.1.20&port=8443&code=ABCDE23456&fp=\(fp)")
        XCTAssertEqual(l, PairLink(host: "192.168.1.20", port: 8443, code: "ABCDE23456", fingerprint: fp))
        XCTAssertNil(PairLink("https://pair?host=a&port=1&code=b&fp=\(fp)"))
        XCTAssertNil(PairLink("zmfhosting://pair?host=a&port=1&code=b&fp=abc"), "a short fingerprint must never be accepted")
        XCTAssertNil(PairLink("zmfhosting://pair?host=a&port=99999&code=b&fp=\(fp)"))
    }
    func testPlusSurvivesInQueries() {
        let a = API(Connection(host: "h", port: 1, fingerprint: fp, token: "t", role: .admin, engineName: "", deviceId: ""))
        XCTAssertTrue(a.request("GET", "x", ["file": "a+b.jar"]).url!.absoluteString.hasSuffix("file=a%2Bb.jar"))
        XCTAssertEqual(a.request("GET", "x").value(forHTTPHeaderField: "Authorization"), "Bearer t")
    }
    func testPairingSurvivesRelaunch() {
        let before = Keychain.load()
        defer { Keychain.save(before) }
        XCTAssertTrue(Keychain.save(Connection(host: "h", port: 1, fingerprint: fp, token: "secret", role: .admin, engineName: "e", deviceId: "d")))
        XCTAssertEqual(Keychain.load()?.token, "secret")
        XCTAssertNotNil(Store().api, "a new launch must find the saved pairing")
        XCTAssertTrue(Keychain.save(nil))
        XCTAssertNil(Keychain.load())
    }
    /// Releasing any of these used to crash the app on some iOS 26 toolchains.
    func testObjectsCanBeReleased() {
        for _ in 0..<20 {
            _ = Store()
            _ = API(Connection(host: "h", port: 1, fingerprint: fp, token: "t", role: .admin, engineName: "", deviceId: ""))
            _ = TileStore()
            _ = MapCamera()
            _ = TerrainScene()
        }
    }
    func testIPv6Address() { XCTAssertEqual(API.url("fd00::1", 8443).absoluteString, "https://[fd00::1]:8443/api/v1/") }

    func testNewServerKeys() throws {
        var n = NewServer()
        n.properties = ["level-seed": "1"]
        n.gamerules = ["keepInventory": "true"]
        let o = try JSONSerialization.jsonObject(with: API.encoder.encode(n)) as! [String: Any]
        XCTAssertNotNil(o["accept_eula"])
        XCTAssertNotNil((o["resources"] as? [String: Any])?["max_heap_mb"])
        XCTAssertEqual((o["gamerules"] as? [String: String])?["keepInventory"], "true", "game rules are case-sensitive")
    }
    func testMesh() {
        var d = Data("ZMF1".utf8)
        func put<T: FixedWidthInteger>(_ v: T) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        put(UInt32(1)); put(Int32(-64)); put(Int32(128)); put(UInt32(2))
        for (x, z) in [(0, 0), (0, 1), (1, 1), (1, 0)] { put(UInt8(x)); put(UInt8(z)); put(Int16(-60)); put(UInt8(255)); put(UInt8(0)); put(UInt8(0)); put(UInt8(255)) }
        let m = MeshTile(d)!
        XCTAssertEqual([m.originX, m.originZ, m.scale, m.quads], [-64, 128, 2, 1])
        let p = m.positions.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
        XCTAssertEqual(Array(p[6..<9]), [2, -60, 2])
        XCTAssertNil(MeshTile(d.dropLast()))
        XCTAssertNil(MeshTile(Data("nope".utf8)))
    }
    func testGlobeRoundTrip() {
        let g = GlobeProjection(centerX: 100, centerZ: -300, blocksPerDegree: 40)
        let b = g.blocks(g.position(1500, 900))
        XCTAssertEqual(b.x, 1500, accuracy: 1e-6)
        XCTAssertEqual(b.z, 900, accuracy: 1e-6)
        XCTAssertGreaterThan(g.position(100, -900).y, 0, "north is up")
    }
    func testRolesAreOrdered() { XCTAssertTrue(Role.owner > .admin && .admin > Role.moderator && .moderator > Role.readonly) }

    /// Runs against a real engine when the workflow provides one.
    func testRealEngine() async throws {
        guard let link = ProcessInfo.processInfo.environment["PAIR_LINK"].flatMap({ PairLink($0) }) else { throw XCTSkip("no engine") }
        let seen = try await API.fingerprint(host: link.host, port: link.port)
        XCTAssertEqual(seen, link.fingerprint)
        var wrong = link
        wrong.fingerprint = fp
        do { _ = try await API.pair(wrong, device: "x"); XCTFail("a foreign certificate was accepted") } catch {}
        let c = try await API.pair(link, device: "unit test")
        let a = API(c)
        let s: EngineStatus = try await a.get("status")
        XCTAssertEqual(s.maxActive, 2)
        let _: EngineSettings = try await a.get("settings")
        let _: [Device] = try await a.get("devices")
        let _: [EngineEvent] = try await a.get("events")
        let _: [AuditEntry] = try await a.get("audit")
        let _: [ExternalServer] = try await a.get("external")
        let _: PairingOffer = try await a.send("POST", "pairing-codes", ["role": Role.readonly])
        for x in s.servers {
            let _: MapInfo = try await a.get("servers/\(x.id)/map")
            let _: NetworkInfo = try await a.get("servers/\(x.id)/network")
            let _: [Metrics] = try await a.get("servers/\(x.id)/metrics")
            let _: [ConsoleLine] = try await a.get("servers/\(x.id)/console")
            let _: [Backup] = try await a.get("servers/\(x.id)/backups")
            let _: [PlayerRecord] = try await a.get("servers/\(x.id)/players")
            let _: [PlayerPosition] = try await a.get("servers/\(x.id)/positions")
            let _: [FileEntry] = try await a.get("servers/\(x.id)/files", ["path": ""])
            let _: FormState = try await a.get("servers/\(x.id)/form")
            let _: [JoinApplication] = try await a.get("servers/\(x.id)/applications")
            let _: [String: String] = try await a.get("servers/\(x.id)/properties")
        }
    }
}
