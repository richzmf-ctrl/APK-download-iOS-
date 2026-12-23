import SceneKit
import SwiftUI

/// One terrain tile as sent by the engine, unpacked for the GPU.
nonisolated struct MeshTile: Sendable {
    var originX, originZ, scale: Int
    var quads: Int
    var positions: Data
    var colors: Data

    /// sRGB bytes to the linear values SceneKit expects in vertex colours.
    private static let linear: [Float] = (0...255).map { v in
        let c = Float(v) / 255
        return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
    }

    init?(_ d: Data) {
        guard d.count >= 20, d.prefix(4) == Data("ZMF1".utf8) else { return nil }
        let r: (Int, Int, Int, Int) = d.withUnsafeBytes { b in
            (Int(b.loadUnaligned(fromByteOffset: 4, as: UInt32.self)), Int(b.loadUnaligned(fromByteOffset: 8, as: Int32.self)), Int(b.loadUnaligned(fromByteOffset: 12, as: Int32.self)), Int(b.loadUnaligned(fromByteOffset: 16, as: UInt32.self)))
        }
        (quads, originX, originZ, scale) = r
        (positions, colors) = (Data(), Data())
        let vertices = r.0 * 4
        guard d.count == 20 + r.0 * 32 else { return nil }
        var p = [Float](), c = [Float]()
        p.reserveCapacity(quads * 12)
        c.reserveCapacity(quads * 12)
        let s = Float(r.3)
        d.withUnsafeBytes { b in
            for i in 0..<vertices {
                let o = 20 + i * 8
                p.append(Float(b[o]) * s)
                p.append(Float(b.loadUnaligned(fromByteOffset: o + 2, as: Int16.self)))
                p.append(Float(b[o + 1]) * s)
                for k in 4..<7 { c.append(Self.linear[Int(b[o + k])]) }
            }
        }
        positions = p.withUnsafeBytes { Data($0) }
        colors = c.withUnsafeBytes { Data($0) }
    }
    static func decode(_ d: Data) async -> MeshTile? { MeshTile(d) }

    func geometry() -> SCNGeometry {
        func source(_ d: Data, _ s: SCNGeometrySource.Semantic) -> SCNGeometrySource {
            SCNGeometrySource(data: d, semantic: s, vectorCount: quads * 4, usesFloatComponents: true, componentsPerVector: 3, bytesPerComponent: 4, dataOffset: 0, dataStride: 12)
        }
        var idx = [UInt32]()
        idx.reserveCapacity(quads * 6)
        for q in 0..<UInt32(quads) { let v = q * 4; idx += [v, v + 1, v + 2, v, v + 2, v + 3] }
        let g = SCNGeometry(sources: [source(positions, .vertex), source(colors, .color)], elements: [SCNGeometryElement(indices: idx, primitiveType: .triangles)])
        let m = SCNMaterial()
        m.lightingModel = .constant
        m.diffuse.contents = UIColor.white
        g.materials = [m]
        return g
    }
}

struct SolidMap: UIViewRepresentable {
    @Environment(Store.self) private var store
    var id: String
    var dim: MapDimension
    var camera: MapCamera
    var players: [PlayerPosition]

    func makeCoordinator() -> TerrainScene { TerrainScene() }
    func makeUIView(context: Context) -> SCNView {
        let c = context.coordinator
        c.setUp(api: store.api, path: "servers/\(id)/map/\(dim.key)", bounds: dim.bounds, camera: camera)
        return c.view
    }
    func updateUIView(_ v: SCNView, context: Context) {
        let c = context.coordinator
        if c.path != "servers/\(id)/map/\(dim.key)" { c.switchTo("servers/\(id)/map/\(dim.key)", dim.bounds) }
        c.jumpIfNeeded(camera.x, camera.z)
        c.show(players, store.api)
        if let t = store.tileChange, t.server == id, t.tile.dim == dim.key { c.changed(t.tile) }
    }
}

/// Streams terrain with a quadtree of detail levels around the camera.
final class TerrainScene: NSObject, UIGestureRecognizerDelegate {
    nonisolated deinit {}
    struct Key: Hashable { var lod, x, z: Int; var span: Int { 64 << lod } }
    let view = SCNView()
    private(set) var path = ""
    private var api: API?
    private var shared: MapCamera?
    private var bounds: [Int]?
    private let world = SCNNode()
    private let eye = SCNNode()
    private var nodes: [Key: SCNNode] = [:]
    private var missing: Set<Key> = []
    private var loading: [Key: Task<Void, Never>] = [:]
    private var wanted: Set<Key> = []
    private var markers: [String: SCNNode] = [:]
    /// SceneKit uses 32-bit floats, so everything is placed relative to a nearby origin.
    private var origin = (x: 0.0, z: 0.0)
    private var target = (x: 0.0, y: 70.0, z: 0.0)
    private var distance = 220.0, yaw = 0.6, pitch = 0.75
    private var lastTile: [Int] = []
    private var needsGround = true

    func setUp(api: API?, path: String, bounds: [Int]?, camera: MapCamera) {
        (self.api, shared) = (api, camera)
        let s = SCNScene()
        s.background.contents = UIColor(red: 0.05, green: 0.07, blue: 0.11, alpha: 1)
        s.rootNode.addChildNode(world)
        eye.camera = SCNCamera()
        eye.camera!.fieldOfView = 55
        s.rootNode.addChildNode(eye)
        view.scene = s
        view.pointOfView = eye
        view.antialiasingMode = .multisampling2X
        view.preferredFramesPerSecond = 60
        view.isAccessibilityElement = true
        view.accessibilityLabel = "3D view of the world"
        let pan = UIPanGestureRecognizer(target: self, action: #selector(move)); pan.maximumNumberOfTouches = 1
        let tilt = UIPanGestureRecognizer(target: self, action: #selector(tilt)); tilt.minimumNumberOfTouches = 2
        let all = [pan, tilt, UIPinchGestureRecognizer(target: self, action: #selector(pinch)), UIRotationGestureRecognizer(target: self, action: #selector(turn))]
        all.forEach { $0.delegate = self; view.addGestureRecognizer($0) }
        (target.x, target.z) = (camera.x, camera.z)
        origin = (camera.x.rounded(), camera.z.rounded())
        distance = min(max(400 / camera.scale / 2.2, 60), 2500)
        switchTo(path, bounds)
    }
    func switchTo(_ p: String, _ b: [Int]?) {
        (path, bounds) = (p, b)
        clear()
        place()
    }
    private func clear() {
        loading.values.forEach { $0.cancel() }
        nodes.values.forEach { $0.removeFromParentNode() }
        markers.values.forEach { $0.removeFromParentNode() }
        (loading, nodes, missing, markers, needsGround) = ([:], [:], [], [:], true)
    }
    /// Follow changes made outside this view, such as "Go To" or following a player.
    func jumpIfNeeded(_ x: Double, _ z: Double) {
        guard abs(x - target.x) > 0.01 || abs(z - target.z) > 0.01 else { return }
        (target.x, target.z) = (x, z)
        place()
    }

    // MARK: Camera

    private func place() {
        if hypot(target.x - origin.x, target.z - origin.z) > 20_000 {
            clear()
            origin = (target.x.rounded(), target.z.rounded())
        }
        if let c = shared, c.x != target.x || c.z != target.z { c.x = target.x; c.z = target.z }
        let flat = cos(pitch) * distance
        eye.position = SCNVector3(target.x - origin.x + sin(yaw) * flat, target.y + sin(pitch) * distance, target.z - origin.z + cos(yaw) * flat)
        eye.eulerAngles = SCNVector3(-pitch, yaw, 0)
        eye.camera!.zNear = max(distance / 200, 0.5)
        eye.camera!.zFar = max(distance * 12, 4000)
        select()
    }
    @objc private func move(_ g: UIPanGestureRecognizer) {
        let t = g.translation(in: view)
        g.setTranslation(.zero, in: view)
        let k = distance * 1.05 / max(view.bounds.height, 1)
        let (dx, dy) = (-t.x * k, -t.y * k / max(sin(pitch), 0.35))
        target.x += cos(yaw) * dx + sin(yaw) * dy
        target.z += -sin(yaw) * dx + cos(yaw) * dy
        place()
    }
    @objc private func tilt(_ g: UIPanGestureRecognizer) {
        let t = g.translation(in: view)
        g.setTranslation(.zero, in: view)
        pitch = min(max(pitch + t.y * 0.006, 0.12), 1.5)
        place()
    }
    @objc private func pinch(_ g: UIPinchGestureRecognizer) {
        distance = min(max(distance / g.scale, 12), 6000)
        g.scale = 1
        place()
    }
    @objc private func turn(_ g: UIRotationGestureRecognizer) {
        yaw += g.rotation
        g.rotation = 0
        place()
    }
    func gestureRecognizer(_: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith _: UIGestureRecognizer) -> Bool { true }

    // MARK: Streaming

    private func inBounds(_ k: Key) -> Bool {
        guard let b = bounds else { return true }
        return (k.x + 1) * k.span > b[0] && k.x * k.span <= b[2] && (k.z + 1) * k.span > b[1] && k.z * k.span <= b[3]
    }
    private func select() {
        let (ex, ez) = (Double(eye.position.x) + origin.x, Double(eye.position.z) + origin.z)
        let height = Double(eye.position.y) - target.y
        var out: Set<Key> = []
        func visit(_ k: Key) {
            guard inBounds(k) else { return }
            let s = Double(k.span)
            let (x0, z0) = (Double(k.x) * s, Double(k.z) * s)
            func far(_ px: Double, _ pz: Double, _ h: Double) -> Double {
                let (dx, dz) = (max(x0 - px, 0, px - x0 - s), max(z0 - pz, 0, pz - z0 - s))
                return (dx * dx + dz * dz + h * h).squareRoot()
            }
            let d = min(far(ex, ez, height), far(target.x, target.z, distance * 0.7))
            if k.lod > 0, d < s * 1.6 {
                for i in 0..<4 { visit(Key(lod: k.lod - 1, x: k.x * 2 + i % 2, z: k.z * 2 + i / 2)) }
            } else if d < max(distance * 5, 1200) { out.insert(k) }
        }
        let top = 64 << 5
        let (cx, cz) = (Int((target.x / Double(top)).rounded(.down)), Int((target.z / Double(top)).rounded(.down)))
        let reach = min(Int(max(distance * 5, 1200)) / top + 1, 6)
        for x in cx - reach...cx + reach { for z in cz - reach...cz + reach { visit(Key(lod: 5, x: x, z: z)) } }
        guard out != wanted || nodes.isEmpty else { return }
        wanted = out
        for (k, t) in loading where !out.contains(k) { t.cancel(); loading[k] = nil }
        let near = out.filter { nodes[$0] == nil && !missing.contains($0) && loading[$0] == nil }.sorted { a, b in dist(a) < dist(b) }
        near.forEach(fetch)
        settle()
    }
    private func dist(_ k: Key) -> Double { hypot((Double(k.x) + 0.5) * Double(k.span) - target.x, (Double(k.z) + 0.5) * Double(k.span) - target.z) }
    private func fetch(_ k: Key) {
        guard let api else { return }
        let p = path
        loading[k] = Task { [weak self] in
            do {
                let d = try await api.data("\(p)/mesh/\(k.lod)/\(k.x)/\(k.z)")
                let m = await MeshTile.decode(d)
                guard let self, !Task.isCancelled, p == self.path else { return }
                if let m, m.quads > 0 {
                    let n = SCNNode(geometry: m.geometry())
                    n.position = SCNVector3(Double(m.originX) - self.origin.x, 0, Double(m.originZ) - self.origin.z)
                    self.nodes[k]?.removeFromParentNode()
                    self.nodes[k] = n
                    self.world.addChildNode(n)
                    if self.needsGround { self.findGround() }
                } else { self.missing.insert(k) }
            } catch {
                guard let self, !Task.isCancelled else { return }
                if (error as? APIError)?.status == 404 { self.missing.insert(k) }
            }
            self?.loading[k] = nil
            self?.settle()
        }
    }
    /// Swap detail levels without holes: an old tile stays until everything replacing it is there.
    private func settle() {
        func overlap(_ a: Key, _ b: Key) -> Bool {
            let (hi, lo) = a.lod >= b.lod ? (a, b) : (b, a)
            let s = hi.lod - lo.lod
            return lo.x >> s == hi.x && lo.z >> s == hi.z
        }
        var kept: [Key] = []
        for (k, n) in nodes where !wanted.contains(k) {
            if wanted.contains(where: { overlap($0, k) && nodes[$0] == nil && !missing.contains($0) }) { kept.append(k) } else { n.removeFromParentNode(); nodes[k] = nil }
        }
        for k in wanted { nodes[k]?.isHidden = kept.contains { overlap($0, k) } }
    }
    /// Rest the camera on the terrain once the tile below it has arrived.
    private func findGround() {
        let (x, z) = (target.x - origin.x, target.z - origin.z)
        let hits = world.hitTestWithSegment(from: SCNVector3(x, 400, z), to: SCNVector3(x, -80, z))
        guard let y = hits.map(\.worldCoordinates.y).max() else { return }
        needsGround = false
        target.y = Double(y)
        place()
    }
    func changed(_ t: Push.Tile) {
        let key = [t.x, t.z, t.chunks]
        guard key != lastTile else { return }
        lastTile = key
        for k in Array(nodes.keys) + Array(missing) {
            let hit = k.span >= 512 ? (t.x * 512) >> (6 + k.lod) == k.x && (t.z * 512) >> (6 + k.lod) == k.z : (k.x * k.span) >> 9 == t.x && (k.z * k.span) >> 9 == t.z
            guard hit else { continue }
            missing.remove(k)
            if wanted.contains(k), loading[k] == nil { fetch(k) }
        }
    }

    // MARK: Players

    func show(_ players: [PlayerPosition], _ api: API?) {
        for (n, m) in markers where !players.contains(where: { $0.name == n }) { m.removeFromParentNode(); markers[n] = nil }
        for p in players {
            let m = markers[p.name] ?? makeMarker(p, api)
            let to = SCNVector3(p.x - origin.x, p.y + 3, p.z - origin.z)
            m.opacity = p.live ? 1 : 0.55
            if markers[p.name] == nil { m.position = to; world.addChildNode(m); markers[p.name] = m }
            else { SCNTransaction.begin(); SCNTransaction.animationDuration = 0.4; m.position = to; SCNTransaction.commit() }
        }
    }
    private func makeMarker(_ p: PlayerPosition, _ api: API?) -> SCNNode {
        let g = SCNPlane(width: 3, height: 3)
        let m = g.firstMaterial!
        (m.lightingModel, m.isDoubleSided, m.readsFromDepthBuffer) = (.constant, true, false)
        m.diffuse.contents = UIColor.systemGreen
        m.diffuse.magnificationFilter = .nearest
        let n = SCNNode(geometry: g)
        n.renderingOrder = 10
        let t = SCNText(string: p.live ? p.name : "\(p.name) (last saved)", extrusionDepth: 0)
        t.font = .systemFont(ofSize: 10, weight: .semibold)
        t.flatness = 0.3
        t.firstMaterial!.lightingModel = .constant
        t.firstMaterial!.diffuse.contents = UIColor.white
        t.firstMaterial!.readsFromDepthBuffer = false
        let l = SCNNode(geometry: t)
        l.scale = SCNVector3(0.14, 0.14, 0.14)
        l.position = SCNVector3(-Float(t.boundingBox.max.x) * 0.07, 1.7, 0)
        l.renderingOrder = 11
        n.addChildNode(l)
        n.constraints = [SCNBillboardConstraint()]
        Task { if let i = await HeadView.load(p.uuid, api) { m.diffuse.contents = i } }
        return n
    }
}
