// Pairing: a viewfinder for the code the Mac shows, and what became of the
// one it saw.

#if os(iOS)
import AVFoundation
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import UIKit

struct PairScreen: View {
    let model: PhoneModel
    /// Whether it's over Home, to pair with another Mac.
    let isOverHome: Bool
    @State private var camera = CameraAccess.current
    @State private var isBadPaste = false
    @Environment(\.theme) private var theme
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                AppIconTile(side: 76)
                Text(title)
                    .font(PhoneFonts.text(31, .heavy, relativeTo: .largeTitle))
                    .tracking(-0.5)
                    .foregroundStyle(theme.text)
                    .padding(.top, 12)
                    .accessibilityAddTraits(.isHeader)
                Text("On your Mac, open Espalier, go to\nSettings ▸ iPhone, and scan the code.")
                    .font(PhoneFonts.text(16.5))
                    .lineSpacing(1)
                    .foregroundStyle(theme.text2)
                    .padding(.top, 7)
                    .accessibilityLabel("On your Mac, open Espalier, go to Settings, then iPhone, and scan the code.")
                viewfinder
                    .padding(.top, 30)
                note
                    .padding(.top, 32)
            }
            .multilineTextAlignment(.center)
            .padding(.horizontal, 22)
            .padding(.top, isOverHome ? 8 : 42)
            .padding(.bottom, 32)
        }
        .scrollBounceBehavior(.basedOnSize)
        .safeAreaInset(edge: .top, spacing: 0) {
            if isOverHome {
                TopBar {
                    model.pairing.reset()
                    _ = model.path.popLast()
                } middle: {
                    EmptyView()
                } trailing: {
                    EmptyView()
                }
            }
        }
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
        .onChange(of: scenePhase) {
            // It may have been allowed in the system's Settings.
            camera = CameraAccess.current
        }
        .sensoryFeedback(trigger: model.pairing.state) { _, new in
            switch new {
            case .pairing: .impact
            case .failed: .error
            case .ready: nil
            }
        }
    }

    private var title: String {
        model.endedMacName != nil ? "Pair Again" : "Pair with Your Mac"
    }

    // MARK: The viewfinder

    private var viewfinder: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 44, style: .continuous)
                .fill(RadialGradient(
                    colors: [RGBA(0x3A4653).color, RGBA(0x1A2129).color],
                    center: UnitPoint(x: 0.4, y: 0.3), startRadius: 0, endRadius: 270
                ))
            if case .ready = model.pairing.state, camera == .allowed {
                CodeScanner { model.scanned($0) }
                    .clipShape(.rect(cornerRadius: 44, style: .continuous))
                    .accessibilityLabel("Camera")
                    .accessibilityHint("Point it at the code on your Mac")
            }
            #if DEBUG
            if let picture = Demo.cameraPicture, case .ready = model.pairing.state {
                Demo.CodeCard(url: picture)
            }
            #endif
            viewfinderContent
                .padding(36)
                .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            ViewfinderCorners()
                .stroke(theme.accent, style: StrokeStyle(lineWidth: 4))
                .padding(22)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
        .frame(width: 306, height: 306)
        // The viewfinder is dark in light too, as a camera's picture is.
        .environment(\.colorScheme, .dark)
        .motion(Motion.arrive, value: model.pairing.state)
    }

    @ViewBuilder
    private var viewfinderContent: some View {
        switch model.pairing.state {
        case .pairing(let macName):
            VStack(spacing: 16) {
                ArcSpinner(size: 34)
                finderText("Pairing with \(macName)\u{2026}", nil)
            }
        case .failed(let failure, let macName):
            VStack(spacing: 18) {
                finderText(Self.title(failure), Self.message(failure, macName: macName))
                Button("Scan Again") { model.pairing.reset() }
                    .buttonStyle(.finder)
            }
        case .ready:
            switch camera {
            case .allowed:
                EmptyView()
            case .undecided:
                VStack(spacing: 18) {
                    finderText("Camera Access Needed", "Espalier uses your camera to scan the pairing code.")
                    Button("Continue") {
                        Task { camera = await CameraAccess.request() }
                    }
                    .buttonStyle(.finder)
                }
            case .denied:
                VStack(spacing: 16) {
                    finderText("Camera Access Denied", "Allow camera access in Settings, or scan the QR code with the Camera app.")
                    Button("Open Settings") {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            openURL(url)
                        }
                    }
                    .buttonStyle(.finder)
                }
            case .none:
                #if DEBUG
                if Demo.cameraPicture == nil { noCamera }
                #else
                noCamera
                #endif
            }
        }
    }

    private var noCamera: some View {
        VStack(spacing: 18) {
            finderText("No Camera Available", isBadPaste ? "The clipboard doesn't contain a valid pairing link." : "Copy the pairing link on your Mac and paste it here.")
            pasteButton
        }
    }

    private var pasteButton: some View {
        Button("Paste Link") {
            let text = UIPasteboard.general.string?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if let code = URL(string: text).flatMap(PairingCode.init(url:)) {
                isBadPaste = false
                model.scanned(code)
            } else {
                isBadPaste = true
            }
        }
        .buttonStyle(.finder)
        .sensoryFeedback(.error, trigger: isBadPaste) { $1 }
    }

    private func finderText(_ title: String, _ message: String?) -> some View {
        VStack(spacing: 4) {
            Text(title)
                .font(PhoneFonts.text(17, .bold))
                .foregroundStyle(theme.text)
            if let message {
                Text(message)
                    .font(PhoneFonts.text(15, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private static func title(_ failure: PairingFailure) -> String {
        switch failure {
        case .codeExpired: "Code Expired"
        case .noAnswer: "Mac Didn't Respond"
        case .noConnection: "No Connection"
        case .failed: "Pairing Failed"
        }
    }

    private static func message(_ failure: PairingFailure, macName: String) -> String {
        switch failure {
        case .codeExpired: "Generate a new code on \(macName)."
        case .noAnswer: "Make sure the pairing code is still open on \(macName) and try again."
        case .noConnection: "Check your internet connection and try again."
        case .failed: "Generate a new code on \(macName) and try again."
        }
    }

    // MARK: The note

    @ViewBuilder
    private var note: some View {
        if let name = model.endedMacName {
            noteCard("Unpaired from \(name)", "All cached data was removed from this iPhone.", "xmark.circle.fill", theme.orange)
        } else {
            noteCard("End-to-End Encrypted", "No account required. Your code is encrypted on your Mac so only this iPhone can read it.", "lock.fill", theme.added)
        }
    }

    private func noteCard(_ title: String, _ message: String, _ systemImage: String, _ tint: ThemeColor) -> some View {
        HStack(spacing: 13) {
            Image(systemName: systemImage)
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(tint)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                Text(title)
                    .font(PhoneFonts.text(16, .bold))
                    .foregroundStyle(theme.text)
                Text(message)
                    .font(PhoneFonts.text(14.5, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .multilineTextAlignment(.leading)
        .padding(.leading, 20)
        .padding(.trailing, 17)
        .padding(.vertical, 15)
        .card()
        .accessibilityElement(children: .combine)
    }
}

extension ButtonStyle where Self == PillowButtonStyle {
    /// The one thing to do in the viewfinder.
    fileprivate static var finder: PillowButtonStyle { PillowButtonStyle(height: 44, fills: false) }
}

/// The four corners of a viewfinder.
private struct ViewfinderCorners: Shape {
    nonisolated func path(in rect: CGRect) -> Path {
        let length: CGFloat = 46
        let radius: CGFloat = 26
        var path = Path()
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let corner = CGPoint(x: rect.minX + rect.width * x, y: rect.minY + rect.height * y)
            let inX = x == 0 ? 1.0 : -1.0
            let inY = y == 0 ? 1.0 : -1.0
            path.move(to: CGPoint(x: corner.x, y: corner.y + length * inY))
            path.addLine(to: CGPoint(x: corner.x, y: corner.y + radius * inY))
            path.addQuadCurve(to: CGPoint(x: corner.x + radius * inX, y: corner.y), control: corner)
            path.addLine(to: CGPoint(x: corner.x + length * inX, y: corner.y))
        }
        return path
    }
}

/// Whether the camera can be used.
private enum CameraAccess {
    case none, undecided, allowed, denied

    static var current: CameraAccess {
        #if DEBUG
        if let demo = Demo.cameraAccess {
            return demo == "denied" ? .denied : .undecided
        }
        #endif
        guard AVCaptureDevice.default(for: .video) != nil else {
            return .none
        }
        return switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: .allowed
        case .notDetermined: .undecided
        default: .denied
        }
    }

    static func request() async -> CameraAccess {
        _ = await AVCaptureDevice.requestAccess(for: .video)
        return current
    }
}

/// The camera's picture, watching for a pairing code.
private struct CodeScanner: UIViewRepresentable {
    let found: (PairingCode) -> Void

    func makeUIView(context: Context) -> CodeScannerView {
        CodeScannerView()
    }

    func updateUIView(_ view: CodeScannerView, context: Context) {
        view.found = found
    }

    static func dismantleUIView(_ view: CodeScannerView, coordinator: ()) {
        view.stop()
    }
}

private final class CodeScannerView: UIView, AVCaptureMetadataOutputObjectsDelegate {
    var found: (PairingCode) -> Void = { _ in }
    private let camera = Camera()

    /// The session, which starts and stops on a queue of its own as both
    /// block.
    nonisolated private final class Camera: @unchecked Sendable {
        let session = AVCaptureSession()
        let queue = DispatchQueue(label: "dev.abdeen.espalier.ios.camera")
    }

    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

    init() {
        super.init(frame: .zero)
        guard let layer = layer as? AVCaptureVideoPreviewLayer else {
            return
        }
        layer.session = camera.session
        layer.videoGravity = .resizeAspectFill
        let output = AVCaptureMetadataOutput()
        guard let device = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: device),
              camera.session.canAddInput(input), camera.session.canAddOutput(output)
        else {
            return
        }
        camera.session.addInput(input)
        camera.session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = output.availableMetadataObjectTypes.contains(.qr) ? [.qr] : []
        camera.queue.async { [camera] in
            camera.session.startRunning()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("Made in code")
    }

    func stop() {
        camera.queue.async { [camera] in
            camera.session.stopRunning()
        }
    }

    nonisolated func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        let codes = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }
        MainActor.assumeIsolated {
            if let code = codes.lazy.compactMap({ URL(string: $0).flatMap(PairingCode.init(url:)) }).first {
                found(code)
            }
        }
    }
}
#endif
