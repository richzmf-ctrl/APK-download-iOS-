import SceneKit
import SwiftUI

/// Maps between block coordinates and the globe. An illustration: Minecraft worlds are flat.
nonisolated struct GlobeProjection: Equatable {
    var centerX, centerZ, blocksPerDegree: Double
    func position(_ x: Double, _ z: Double, radius: Double = 1) -> SIMD3<Double> {
        let (lon, lat) = ((x - centerX) / blocksPerDegree * .pi / 180, -(z - centerZ) / blocksPerDegree * .pi / 180)
        return SIMD3(cos(lat) * sin(lon), sin(lat), cos(lat) * cos(lon)) * radius
    }
    func blocks(_ p: SIMD3<Double>) -> (x: Double, z: Double) {
        let r = (p.x * p.x + p.y * p.y + p.z * p.z).squareRoot()
        let (lon, lat) = (atan2(p.x, p.z) * 180 / .pi, asin(p.y / r) * 180 / .pi)
        return (centerX + lon * blocksPerDegree, centerZ - lat * blocksPerDegree)
    }
}

struct GlobeMap: View {
    @Environment(Store.self) private var store
    var id: String
    var dim: MapDimension
    var players: [PlayerPosition]
    var open: (Double, Double) -> Void
    @State private var texture: UIImage?
    @State private var projection: GlobeProjection?
    @State private var error: String?

    var body: some View {
        ZStack {
            Color(red: 0.02, green: 0.03, blue: 0.06)
            if let texture, let projection {
                GlobeScene(texture: texture, projection: projection, players: players, api: store.api, open: open)
                    .overlay(alignment: .top) { Text("The explored world wrapped onto a globe. Tap a place to open it in 2D.").font(.caption).multilineTextAlignment(.center).padding(.horizontal, 14).padding(.vertical, 8).glassEffect().padding(.top, 120).padding(.horizontal) }
            } else if let error { Text(error).foregroundStyle(.white) } else { ProgressView("Building the globe…").tint(.white).foregroundStyle(.white) }
        }
        .task(id: dim.key) {
            guard let api = store.api else { return }
            do {
                let (d, h) = try await api.raw(api.request("GET", "servers/\(id)/map/\(dim.key)/globe"))
                func num(_ k: String) -> Double? { h.value(forHTTPHeaderField: k).flatMap(Double.init) }
                guard let i = UIImage(data: d), let x = num("x-center-x"), let z = num("x-center-z"), let b = num("x-blocks-per-degree"), b > 0 else { error = "The engine sent an unreadable globe."; return }
                (texture, projection) = (i, GlobeProjection(centerX: x, centerZ: z, blocksPerDegree: b))
            } catch where !Task.isCancelled { self.error = Store.explain(error) } catch {}
        }
    }
}

private struct GlobeScene: UIViewRepresentable {
    var texture: UIImage
    var projection: GlobeProjection
    var players: [PlayerPosition]
    var api: API?
    var open: (Double, Double) -> Void

    final class Coordinator: NSObject {
        nonisolated deinit {}
        let globe = SCNNode()
        var projection: GlobeProjection?
        var open: (Double, Double) -> Void = { _, _ in }
        var markers: [String: SCNNode] = [:]
        @objc func tap(_ g: UITapGestureRecognizer) {
            guard let v = g.view as? SCNView, let h = v.hitTest(g.location(in: v), options: [.rootNode: globe, .ignoreChildNodes: true]).first, let p = projection else { return }
            let c = h.localCoordinates
            let b = p.blocks(SIMD3(Double(c.x), Double(c.y), Double(c.z)))
            open(b.x, b.z)
        }
    }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> SCNView {
        let v = SCNView()
        let s = SCNScene()
        s.background.contents = UIColor(red: 0.02, green: 0.03, blue: 0.06, alpha: 1)
        let g = context.coordinator.globe
        g.geometry = Self.sphere()
        g.geometry!.firstMaterial!.diffuse.contents = texture
        s.rootNode.addChildNode(g)
        let eye = SCNNode()
        eye.camera = SCNCamera()
        eye.camera!.fieldOfView = 40
        eye.camera!.zNear = 0.01
        eye.position = SCNVector3(0, 0, 4.2)
        s.rootNode.addChildNode(eye)
        (v.scene, v.pointOfView, v.antialiasingMode, v.allowsCameraControl) = (s, eye, .multisampling4X, true)
        v.defaultCameraController.interactionMode = .orbitTurntable
        v.defaultCameraController.maximumVerticalAngle = 85
        v.defaultCameraController.minimumVerticalAngle = -85
        v.addGestureRecognizer(UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.tap)))
        v.isAccessibilityElement = true
        v.accessibilityLabel = "The explored world as a globe"
        return v
    }
    func updateUIView(_ v: SCNView, context: Context) {
        let c = context.coordinator
        (c.projection, c.open) = (projection, open)
        for (n, m) in c.markers where !players.contains(where: { $0.name == n }) { m.removeFromParentNode(); c.markers[n] = nil }
        for p in players {
            let q = projection.position(p.x, p.z, radius: 1.03)
            let m = c.markers[p.name] ?? {
                let g = SCNPlane(width: 0.09, height: 0.09)
                (g.firstMaterial!.lightingModel, g.firstMaterial!.diffuse.contents, g.firstMaterial!.diffuse.magnificationFilter) = (.constant, UIColor.systemGreen, .nearest)
                let n = SCNNode(geometry: g)
                n.constraints = [SCNBillboardConstraint()]
                c.globe.addChildNode(n)
                c.markers[p.name] = n
                Task { if let i = await HeadView.load(p.uuid, api) { g.firstMaterial!.diffuse.contents = i } }
                return n
            }()
            m.opacity = p.live ? 1 : 0.55
            m.position = SCNVector3(q.x, q.y, q.z)
        }
    }
    /// Built by hand so the texture lines up exactly with `GlobeProjection`.
    private static func sphere() -> SCNGeometry {
        let (cols, rows) = (96, 48)
        var v: [SCNVector3] = [], t: [CGPoint] = [], i: [UInt32] = []
        for r in 0...rows {
            for c in 0...cols {
                let (u, w) = (Double(c) / Double(cols), Double(r) / Double(rows))
                let (lon, lat) = ((u - 0.5) * 2 * .pi, (0.5 - w) * .pi)
                v.append(SCNVector3(cos(lat) * sin(lon), sin(lat), cos(lat) * cos(lon)))
                t.append(CGPoint(x: u, y: w))
                if r < rows, c < cols {
                    let a = UInt32(r * (cols + 1) + c), b = a + UInt32(cols + 1)
                    i += [a, b, a + 1, a + 1, b, b + 1]
                }
            }
        }
        let g = SCNGeometry(sources: [SCNGeometrySource(vertices: v), SCNGeometrySource(textureCoordinates: t)], elements: [SCNGeometryElement(indices: i, primitiveType: .triangles)])
        let m = SCNMaterial()
        m.lightingModel = .constant
        g.materials = [m]
        return g
    }
}
