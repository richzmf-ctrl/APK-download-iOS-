import AVFoundation
import SwiftUI

struct WelcomeView: View {
    @Environment(Store.self) private var store
    @Binding var offered: PairLink?
    @State private var scanning = false
    @State private var manual = false
    @State private var busy = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Two worlds.\nEndless adventures.").font(.largeTitle.bold())
                        Text("Your servers run on your Windows computer. This app is the control panel.").foregroundStyle(.secondary)
                    }
                    VStack(alignment: .leading, spacing: 20) {
                        step(1, "Install ZMF Hosting Engine on your computer.")
                        step(2, "Open “Pair a Phone” from its Start menu folder.")
                        step(3, "Scan the code it shows.")
                    }
                    VStack(spacing: 12) {
                        Button { scanning = true } label: { Label("Scan Pairing Code", systemImage: "qrcode.viewfinder").frame(maxWidth: .infinity) }
                            .buttonStyle(.glassProminent)
                        Button("Enter Code by Hand") { manual = true }.buttonStyle(.glass)
                    }
                    .controlSize(.large)
                    .frame(maxWidth: .infinity)
                    Text("Your computer must stay on and connected. Locking this iPhone, or closing the app, never stops your servers.").font(.footnote).foregroundStyle(.secondary)
                }
                .padding(24)
                .frame(maxWidth: 520)
                .frame(maxWidth: .infinity)
            }
            .navigationTitle("ZMF Server Hosting")
            .navigationBarTitleDisplayMode(.inline)
            .overlay { if busy { ProgressView("Pairing…").padding(24).glassEffect(.regular, in: .rect(cornerRadius: 20)) } }
        }
        .sheet(isPresented: $scanning) { ScanSheet { offered = $0; scanning = false } }
        .sheet(isPresented: $manual) { ManualPairing() }
        .alert("Pair with this engine?", isPresented: Binding(get: { offered != nil }, set: { if !$0 { offered = nil } }), presenting: offered) { l in
            Button("Pair") { Task { await pair(l) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("\($0.host):\($0.port)") }
    }
    private func step(_ n: Int, _ s: LocalizedStringKey) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            Text("\(n)").font(.headline.monospacedDigit()).frame(width: 28, height: 28).background(Color.accentColor.opacity(0.2), in: .rect(cornerRadius: 6))
            Text(s)
        }
    }
    private func pair(_ l: PairLink) async {
        busy = true
        defer { busy = false }
        do { try await store.pair(l) } catch { store.toast = Store.explain(error) }
    }
}

struct ScanSheet: View {
    @Environment(\.dismiss) private var dismiss
    var found: (PairLink) -> Void
    @State private var allowed: Bool?
    @State private var wrong = false
    var body: some View {
        NavigationStack {
            Group {
                switch allowed {
                case true?:
                    Scanner { s in if let l = PairLink(s) { found(l) } else { wrong = true } }
                        .ignoresSafeArea()
                        .overlay(alignment: .bottom) {
                            Text(wrong ? "That isn't a ZMF pairing code." : "Point the camera at the code on your computer.").padding(14).glassEffect().padding(30)
                        }
                case false?:
                    ContentUnavailableView("Camera access is off", systemImage: "camera", description: Text("Allow the camera in Settings, or enter the code by hand."))
                case nil: ProgressView()
                }
            }
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel", systemImage: "xmark") { dismiss() } } }
        }
        .task { allowed = await AVCaptureDevice.requestAccess(for: .video) }
    }
}

/// Without the QR code the fingerprint has to be compared by eye before the code is sent.
struct ManualPairing: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var host = ""
    @State private var port = "8443"
    @State private var code = ""
    @State private var seen: String?
    @State private var error: String?
    @State private var busy = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Address, for example 192.168.1.20", text: $host).keyboardType(.URL)
                    TextField("Port", text: $port).keyboardType(.numberPad)
                    TextField("Pairing code", text: $code).textInputAutocapitalization(.characters)
                }
                .autocorrectionDisabled().textInputAutocapitalization(.never)
                .disabled(seen != nil)
                if let seen {
                    Section {
                        Text(stride(from: 0, to: 16, by: 4).map { i in String(Array(seen)[i..<i + 4]) }.joined(separator: " ")).font(.title2.monospaced())
                        Button("It Matches, Pair") { run { try await store.pair(PairLink(host: clean, port: Int(port) ?? 8443, code: code, fingerprint: seen)); dismiss() } }.bold()
                        Button("It Doesn't Match", role: .destructive) { self.seen = nil; error = "Pairing was stopped. Something else may be answering at this address." }
                    } header: { Text("Compare the fingerprint") } footer: { Text("Your computer shows the same characters below the pairing code. If they differ, don't continue.") }
                } else {
                    Button("Continue") { run { seen = try await API.fingerprint(host: clean, port: Int(port) ?? 8443) } }.disabled(clean.isEmpty || code.count < 10)
                }
                if let error { Text(error).foregroundStyle(.red) }
            }
            .disabled(busy)
            .navigationTitle("Enter Code")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel", systemImage: "xmark") { dismiss() } } }
        }
    }
    private var clean: String { host.trimmingCharacters(in: .whitespaces) }
    private func run(_ f: @escaping () async throws -> Void) {
        busy = true
        error = nil
        Task {
            do { try await f() } catch { self.error = Store.explain(error) }
            busy = false
        }
    }
}
