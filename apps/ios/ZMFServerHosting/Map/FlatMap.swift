import SwiftUI

/// Loads and keeps map tiles. A tile stays visible until its newer version has arrived.
@Observable final class TileStore {
    nonisolated deinit {}
    struct Key: Hashable { var zoom, x, z: Int }
    private(set) var images: [Key: Image] = [:]
    @ObservationIgnored private var missing: Set<Key> = []
    @ObservationIgnored private var loading: Set<Key> = []
    @ObservationIgnored private var used: [Key: Int] = [:]
    @ObservationIgnored private var clock = 0
    private let limit = 160

    func need(_ keys: [Key], _ api: API?, _ path: String) {
        clock += 1
        for k in keys {
            used[k] = clock
            guard images[k] == nil, !missing.contains(k) else { continue }
            fetch(k, api, path)
        }
        if images.count > limit {
            for (k, _) in images.keys.map({ ($0, used[$0] ?? 0) }).sorted(by: { $0.1 < $1.1 }).prefix(images.count - limit) { images[k] = nil }
        }
    }
    func changed(_ x: Int, _ z: Int, maxZoom: Int, _ api: API?, _ path: String) {
        for l in 0...maxZoom {
            let k = Key(zoom: l, x: x >> l, z: z >> l)
            missing.remove(k)
            if images[k] != nil { fetch(k, api, path) }
        }
    }
    private func fetch(_ k: Key, _ api: API?, _ path: String) {
        guard let api, loading.insert(k).inserted else { return }
        Task {
            defer { loading.remove(k) }
            do {
                let d = try await api.data("\(path)/tile/\(k.zoom)/\(k.x)/\(k.z)")
                if let i = UIImage(data: d), let ready = await i.byPreparingForDisplay() { images[k] = Image(uiImage: ready) }
            } catch let e as APIError where e.status == 404 { missing.insert(k) } catch {}
        }
    }
}

struct FlatMap: View {
    @Environment(Store.self) private var store
    @Environment(\.displayScale) private var pixels
    var id: String
    var dim: MapDimension
    var info: MapInfo
    var camera: MapCamera
    var players: [PlayerPosition]
    var waypoints: [Waypoint]
    @Binding var following: String?
    var select: (PlayerPosition) -> Void
    @State private var tiles = TileStore()
    @State private var dragStart: (Double, Double)?
    @State private var pinch: (scale: Double, x: Double, z: Double)?

    private var path: String { "servers/\(id)/map/\(dim.key)" }
    private var zoom: Int { min(max(Int(log2(1.0 / (camera.scale * Double(pixels))).rounded(.down)), 0), info.maxZoom) }

    var body: some View {
        GeometryReader { g in
            let size = g.size
            ZStack {
                Canvas(opaque: true) { c, s in draw(c, s) }
                ForEach(waypoints) { w in
                    VStack(spacing: 2) { Image(systemName: "mappin.circle.fill").font(.title3).foregroundStyle(.white, .red); label(w.name) }.position(point(w.x, w.z, size)).allowsHitTesting(false)
                }
                if dim.key == "overworld", let s = info.world.spawn, s.count == 3 {
                    VStack(spacing: 2) { Image(systemName: "house.circle.fill").font(.title3).foregroundStyle(.white, .blue); label("Spawn") }.position(point(Double(s[0]), Double(s[2]), size)).allowsHitTesting(false)
                }
                ForEach(players) { p in
                    Button { select(p) } label: {
                        VStack(spacing: 2) {
                            HeadView(uuid: p.uuid, size: 30).saturation(p.live ? 1 : 0)
                                .overlay { RoundedRectangle(cornerRadius: 4).strokeBorder(p.live ? Color.brand : .gray, lineWidth: 2) }
                                .overlay { if p.live, let y = p.yaw { Image(systemName: "arrowtriangle.down.fill").font(.caption2).foregroundStyle(Color.brand).offset(y: 23).rotationEffect(.degrees(y)) } }
                            label(p.live ? p.name : "\(p.name), last saved")
                        }
                    }
                    .buttonStyle(.plain)
                    .position(point(p.x, p.z, size))
                    .animation(.linear(duration: 0.4), value: p)
                }
                Image(systemName: "plus").font(.footnote.weight(.semibold)).foregroundStyle(.white).shadow(color: .black, radius: 2).allowsHitTesting(false).accessibilityHidden(true)
            }
            .contentShape(.rect)
            .gesture(drag.simultaneously(with: magnify(size)))
            .onTapGesture(count: 2) { p in zoomBy(2, at: p, size) }
            .overlay(alignment: .topTrailing) {
                VStack(spacing: 8) {
                    Button("Zoom In", systemImage: "plus") { zoomBy(2, at: CGPoint(x: size.width / 2, y: size.height / 2), size) }
                    Button("Zoom Out", systemImage: "minus") { zoomBy(0.5, at: CGPoint(x: size.width / 2, y: size.height / 2), size) }
                }
                .labelStyle(.iconOnly).buttonStyle(.glass).padding()
            }
            .overlay(alignment: .topLeading) {
                Text("X \(Int(camera.x.rounded(.down)))  Z \(Int(camera.z.rounded(.down)))").font(.caption.monospacedDigit()).padding(.horizontal, 12).padding(.vertical, 6).glassEffect().padding()
            }
            .task(id: visible(size, zoom)) { tiles.need(visible(size, zoom), store.api, path) }
        }
        .clipped()
        .id(dim.key)
        .onChange(of: store.tileChange.map { [$0.tile.x, $0.tile.z, $0.tile.chunks] }) {
            if let c = store.tileChange, c.server == id, c.tile.dim == dim.key { tiles.changed(c.tile.x, c.tile.z, maxZoom: info.maxZoom, store.api, path) }
        }
    }
    private func label(_ s: String) -> some View { Text(s).font(.caption2.weight(.semibold)).foregroundStyle(.white).padding(.horizontal, 5).padding(.vertical, 1).background(.black.opacity(0.65), in: .rect(cornerRadius: 4)).fixedSize() }

    // MARK: Geometry

    private func point(_ x: Double, _ z: Double, _ s: CGSize) -> CGPoint { CGPoint(x: (x - camera.x) * camera.scale + s.width / 2, y: (z - camera.z) * camera.scale + s.height / 2) }
    private func visible(_ s: CGSize, _ zoom: Int) -> [TileStore.Key] {
        guard s.width > 0 else { return [] }
        let span = Double(512 << zoom)
        let (w, h) = (s.width / 2 / camera.scale, s.height / 2 / camera.scale)
        let xs = Int(((camera.x - w) / span).rounded(.down))...Int(((camera.x + w) / span).rounded(.down))
        let zs = Int(((camera.z - h) / span).rounded(.down))...Int(((camera.z + h) / span).rounded(.down))
        // Skip tiles outside the explored area.
        let b = dim.bounds
        return xs.flatMap { x in zs.map { TileStore.Key(zoom: zoom, x: x, z: $0) } }.filter { k in
            guard let b else { return true }
            let t = 512 << zoom
            return (k.x + 1) * t > b[0] && k.x * t <= b[2] && (k.z + 1) * t > b[1] && k.z * t <= b[3]
        }
    }
    private func draw(_ c: GraphicsContext, _ s: CGSize) {
        c.fill(Path(CGRect(origin: .zero, size: s)), with: .color(Color(red: 0.03, green: 0.04, blue: 0.06)))
        // Coarser tiles underneath stand in until the sharp ones arrive.
        for l in stride(from: info.maxZoom, through: zoom, by: -1) {
            for k in visible(s, l) {
                guard let i = tiles.images[k] else { continue }
                let span = Double(512 << l)
                let (a, b) = (point(Double(k.x) * span, Double(k.z) * span, s), point(Double(k.x + 1) * span, Double(k.z + 1) * span, s))
                func snap(_ v: Double) -> Double { (v * pixels).rounded() / pixels }
                c.draw(i.interpolation(camera.scale * pixels > 1 ? .none : .medium), in: CGRect(x: snap(a.x), y: snap(a.y), width: snap(b.x) - snap(a.x), height: snap(b.y) - snap(a.y)))
            }
        }
        if let z = info.world.borderSize, z < 5e7, let m = info.world.borderCenter, m.count == 2 {
            let (a, b) = (point(m[0] - z / 2, m[1] - z / 2, s), point(m[0] + z / 2, m[1] + z / 2, s))
            c.stroke(Path(CGRect(x: a.x, y: a.y, width: b.x - a.x, height: b.y - a.y)), with: .color(.cyan), lineWidth: 2)
        }
    }

    // MARK: Gestures

    private var drag: some Gesture {
        DragGesture(minimumDistance: 4)
            .onChanged { v in
                following = nil
                let s = dragStart ?? (camera.x + v.translation.width / camera.scale, camera.z + v.translation.height / camera.scale)
                if dragStart == nil { dragStart = s }
                if pinch == nil { (camera.x, camera.z) = (s.0 - v.translation.width / camera.scale, s.1 - v.translation.height / camera.scale) }
            }
            .onEnded { v in
                if pinch == nil {
                    let (dx, dz) = ((v.predictedEndTranslation.width - v.translation.width) / camera.scale, (v.predictedEndTranslation.height - v.translation.height) / camera.scale)
                    withAnimation(.easeOut(duration: 0.4)) { camera.x -= dx * 0.5; camera.z -= dz * 0.5 }
                }
                dragStart = nil
            }
    }
    private func magnify(_ size: CGSize) -> some Gesture {
        MagnifyGesture()
            .onChanged { v in
                let (ox, oy) = (v.startLocation.x - size.width / 2, v.startLocation.y - size.height / 2)
                let p = pinch ?? (camera.scale, camera.x + ox / camera.scale, camera.z + oy / camera.scale)
                pinch = p
                dragStart = nil
                camera.scale = clamp(p.scale * v.magnification)
                (camera.x, camera.z) = (p.x - ox / camera.scale, p.z - oy / camera.scale)
            }
            .onEnded { _ in (pinch, dragStart) = (nil, nil) }
    }
    private func zoomBy(_ f: Double, at p: CGPoint, _ size: CGSize) {
        let (ox, oy) = (p.x - size.width / 2, p.y - size.height / 2)
        let (x, z, n) = (camera.x + ox / camera.scale, camera.z + oy / camera.scale, clamp(camera.scale * f))
        camera.scale = n
        (camera.x, camera.z) = (x - ox / n, z - oy / n)
        Haptics.tap()
    }
    private func clamp(_ s: Double) -> Double { min(max(s, 1.0 / (Double(pixels) * Double(2 << info.maxZoom))), 24.0) }
}
