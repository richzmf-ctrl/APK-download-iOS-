import AVFoundation
import CoreImage.CIFilterBuiltins
import SwiftUI

extension ServerState {
    var color: Color {
        switch self {
        case .running: Color.brand
        case .crashed, .installfailed: .red
        case .stopped: .secondary
        case .installing, .starting, .stopping: .orange
        }
    }
}

struct StateLabel: View {
    var state: ServerState
    var body: some View {
        HStack(spacing: 6) {
            // A block, not a dot: the shape also differs when offline, for colour-blind users.
            RoundedRectangle(cornerRadius: 2)
                .fill(state == .stopped ? .clear : state.color)
                .strokeBorder(state.color, lineWidth: 1.5)
                .frame(width: 10, height: 10)
                .phaseAnimator([1, 0.35]) { v, o in v.opacity(state.busy ? o : 1) } animation: { _ in .easeInOut(duration: 0.7) }
            Text(state.title).foregroundStyle(state == .stopped ? .secondary : .primary)
        }
        .font(.subheadline.weight(.medium))
        .accessibilityElement(children: .combine)
    }
}

/// The real terrain around spawn, as rendered by the engine. Plain until a world exists.
struct WorldBanner: View {
    @Environment(Store.self) private var store
    var id: String
    @State private var image: UIImage?

    var body: some View {
        Rectangle()
            .fill(Color(.tertiarySystemFill))
            .overlay {
                if let image {
                    Image(uiImage: image).resizable().interpolation(.none).scaledToFill()
                } else {
                    Image(systemName: "mountain.2").font(.title).foregroundStyle(.tertiary)
                }
            }
            .clipped()
            .accessibilityHidden(true)
            .task(id: store.server(id)?.state) { await load() }
    }
    private func load() async {
        guard let api = store.api, let m: MapInfo = try? await api.get("servers/\(id)/map"), let d = m.dimensions.first(where: { $0.key == "overworld" }), d.chunks > 0 else { return }
        let s = m.world.spawn ?? [((d.bounds?[0] ?? 0) + (d.bounds?[2] ?? 0)) / 2, 64, ((d.bounds?[1] ?? 0) + (d.bounds?[3] ?? 0)) / 2]
        guard s.count == 3 else { return }
        // Stitch the tiles around spawn, so it can sit anywhere in its region.
        let (w, h) = (360, 180)
        let (x0, z0) = (s[0] - w / 2, s[2] - h / 2)
        let f = UIGraphicsImageRendererFormat()
        f.scale = 1
        var tiles: [(Int, Int, UIImage)] = []
        for tx in (x0 >> 9)...((x0 + w) >> 9) {
            for tz in (z0 >> 9)...((z0 + h) >> 9) {
                if let b = try? await api.data("servers/\(id)/map/overworld/tile/0/\(tx)/\(tz)"), let i = UIImage(data: b) { tiles.append((tx * 512 - x0, tz * 512 - z0, i)) }
            }
        }
        guard !tiles.isEmpty else { return }
        image = UIGraphicsImageRenderer(size: CGSize(width: w, height: h), format: f).image { _ in tiles.forEach { $0.2.draw(at: CGPoint(x: $0.0, y: $0.1)) } }
    }
}

/// A player's skin head, or a neutral placeholder when Mojang has no custom skin for them.
struct HeadView: View {
    @Environment(Store.self) private var store
    var uuid: String?
    var size: CGFloat = 36
    @State private var image: UIImage?
    private static let cache = NSCache<NSString, UIImage>()

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable().interpolation(.none)
            } else {
                Image(systemName: "person.fill").foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity).background(Color(.tertiarySystemFill))
            }
        }
        .frame(width: size, height: size)
        .clipShape(.rect(cornerRadius: size / 9))
        .task(id: uuid) { image = await Self.load(uuid, store.api) }
    }
    static func load(_ uuid: String?, _ api: API?) async -> UIImage? {
        guard let uuid, let api else { return nil }
        if let i = cache.object(forKey: uuid as NSString) { return i }
        guard let d = try? await api.data("heads/\(uuid)"), let i = UIImage(data: d) else { return nil }
        cache.setObject(i, forKey: uuid as NSString)
        return i
    }
}

struct Gauge: View {
    var title: String
    var value: String
    var fraction: Double?
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.caption).foregroundStyle(.secondary)
            Text(value).font(.headline).monospacedDigit().contentTransition(.numericText()).lineLimit(1).minimumScaleFactor(0.7)
            ProgressView(value: min(max(fraction ?? 0, 0), 1)).tint((fraction ?? 0) > 0.9 ? .red : Color.brand).opacity(fraction == nil ? 0 : 1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

struct QRCode: View {
    var text: String
    var body: some View {
        if let i = Self.image(text) {
            Image(uiImage: i).interpolation(.none).resizable().scaledToFit().padding(12).background(.white, in: .rect(cornerRadius: 12)).accessibilityLabel("QR code for \(text)")
        }
    }
    static func image(_ s: String) -> UIImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(s.utf8)
        guard let o = f.outputImage, let c = CIContext().createCGImage(o, from: o.extent) else { return nil }
        return UIImage(cgImage: c)
    }
}

func megabytes(_ mb: Int) -> String { Int64(mb * 1_048_576).formatted(.byteCount(style: .memory)) }
func bytes(_ b: Int) -> String { Int64(b).formatted(.byteCount(style: .file)) }
func duration(_ s: Int) -> String { Duration.seconds(s).formatted(.units(allowed: [.days, .hours, .minutes], width: .abbreviated, maximumUnitCount: 2)) }

/// Load, show progress, explain failures with a way to retry.
struct Loader<T, Content: View>: View {
    @Environment(Store.self) private var store
    var id: AnyHashable = 0
    var load: (API) async throws -> T
    @ViewBuilder var content: (Binding<T>) -> Content
    @State private var value: T?
    @State private var error: String?
    @State private var attempt = 0

    var body: some View {
        Group {
            if value != nil {
                content(Binding(get: { value! }, set: { value = $0 }))
            } else if let error {
                ContentUnavailableView {
                    Label("Couldn't load", systemImage: "exclamationmark.triangle")
                } description: { Text(error) } actions: { Button("Try Again") { attempt += 1 }.buttonStyle(.bordered) }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: [id, AnyHashable(attempt)]) { await run() }
        .refreshable { await run() }
    }
    private func run() async {
        guard let api = store.api else { return }
        do { value = try await load(api); error = nil } catch where !Task.isCancelled { if value == nil { self.error = Store.explain(error) } else { store.toast = Store.explain(error) } } catch {}
    }
}

struct ShareItem: Identifiable { let id = UUID(); var url: URL }
struct ShareSheet: UIViewControllerRepresentable {
    var url: URL
    func makeUIViewController(context: Context) -> UIActivityViewController { UIActivityViewController(activityItems: [url], applicationActivities: nil) }
    func updateUIViewController(_: UIActivityViewController, context: Context) {}
}

struct Scanner: UIViewControllerRepresentable {
    var found: (String) -> Void
    func makeUIViewController(context: Context) -> Controller { Controller(found) }
    func updateUIViewController(_: Controller, context: Context) {}

    final class Controller: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        nonisolated deinit {}
        private let found: (String) -> Void
        nonisolated(unsafe) private let session = AVCaptureSession()
        private var layer: AVCaptureVideoPreviewLayer?
        init(_ f: @escaping (String) -> Void) { found = f; super.init(nibName: nil, bundle: nil) }
        required init?(coder: NSCoder) { nil }
        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .black
            guard let d = AVCaptureDevice.default(for: .video), let i = try? AVCaptureDeviceInput(device: d), session.canAddInput(i) else { return }
            session.addInput(i)
            let o = AVCaptureMetadataOutput()
            session.addOutput(o)
            o.setMetadataObjectsDelegate(self, queue: .main)
            o.metadataObjectTypes = [.qr]
            let l = AVCaptureVideoPreviewLayer(session: session)
            l.videoGravity = .resizeAspectFill
            view.layer.addSublayer(l)
            layer = l
        }
        override func viewDidLayoutSubviews() { layer?.frame = view.bounds }
        override func viewWillAppear(_ a: Bool) {
            super.viewWillAppear(a)
            DispatchQueue.global().async { [self] in session.startRunning() }
        }
        override func viewWillDisappear(_ a: Bool) {
            super.viewWillDisappear(a)
            DispatchQueue.global().async { [self] in session.stopRunning() }
        }
        nonisolated func metadataOutput(_: AVCaptureMetadataOutput, didOutput m: [AVMetadataObject], from _: AVCaptureConnection) {
            guard let s = (m.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }
            MainActor.assumeIsolated { found(s) }
        }
    }
}
