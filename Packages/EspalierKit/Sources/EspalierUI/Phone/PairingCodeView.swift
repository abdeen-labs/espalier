// The pairing code: a QR code with round modules, dark on cream in light and
// dark alike, so a camera reads it either way.

import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI

/// A QR code's modules, row by row, without the quiet zone around them.
nonisolated struct QRCode: Equatable {
    let size: Int
    private let modules: [Bool]

    /// The code of `text`, with error correction M (15%).
    init?(_ text: String) {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let image = filter.outputImage else {
            return nil
        }
        let width = Int(image.extent.width)
        let height = Int(image.extent.height)
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        CIContext(options: [.workingColorSpace: NSNull()]).render(
            image,
            toBitmap: &pixels,
            rowBytes: width * 4,
            bounds: image.extent,
            format: .RGBA8,
            colorSpace: nil
        )
        func isDark(_ x: Int, _ y: Int) -> Bool {
            pixels[(y * width + x) * 4] < 128
        }
        // The filter leaves a margin; the finder patterns touch the
        // code's edges.
        guard let margin = (0..<min(width, height)).first(where: { isDark($0, $0) }) else {
            return nil
        }
        let size = width - 2 * margin
        guard size > 0, width == height else {
            return nil
        }
        self.size = size
        modules = (0..<size * size).map { isDark($0 % size + margin, $0 / size + margin) }
    }

    func isDark(_ x: Int, _ y: Int) -> Bool {
        x >= 0 && y >= 0 && x < size && y < size && modules[y * size + x]
    }

    /// Whether a module is part of one of the three finder patterns, which
    /// are drawn whole.
    func isFinder(_ x: Int, _ y: Int) -> Bool {
        (x < 7 && y < 7) || (x >= size - 7 && y < 7) || (x < 7 && y >= size - 7)
    }

    /// The code's shape in `side` points: modules rounded where they end and
    /// joined where they touch, and the finder patterns as rounded squares.
    func path(side: CGFloat) -> Path {
        let module = side / CGFloat(size)
        var path = Path()
        for y in 0..<size {
            for x in 0..<size where isDark(x, y) && !isFinder(x, y) {
                let (left, right, up, down) = (isDark(x - 1, y), isDark(x + 1, y), isDark(x, y - 1), isDark(x, y + 1))
                let radius = module * 0.5
                path.addRoundedRect(
                    in: CGRect(x: CGFloat(x) * module, y: CGFloat(y) * module, width: module, height: module),
                    cornerRadii: RectangleCornerRadii(
                        topLeading: left || up ? 0 : radius,
                        bottomLeading: left || down ? 0 : radius,
                        bottomTrailing: right || down ? 0 : radius,
                        topTrailing: right || up ? 0 : radius
                    )
                )
            }
        }
        for (x, y) in [(0, 0), (size - 7, 0), (0, size - 7)] {
            let frame = CGRect(x: CGFloat(x) * module, y: CGFloat(y) * module, width: 7 * module, height: 7 * module)
            let ring = Path(roundedRect: frame, cornerRadius: 2.2 * module, style: .continuous)
                .subtracting(Path(roundedRect: frame.insetBy(dx: module, dy: module), cornerRadius: 1.4 * module, style: .continuous))
            path.addPath(ring)
            path.addRoundedRect(in: frame.insetBy(dx: 2 * module, dy: 2 * module), cornerSize: CGSize(width: module, height: module), style: .continuous)
        }
        return path
    }
}

/// A link's QR code on its card.
struct PairingCodeView: View {
    let url: URL

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Metrics.Radius.card, style: .continuous)
        Group {
            if let code = QRCode(url.absoluteString) {
                Canvas { context, size in
                    context.fill(code.path(side: size.width), with: .color(Self.ink))
                }
                .frame(width: Metrics.PairingSheet.code, height: Metrics.PairingSheet.code)
            } else {
                Color.clear
                    .frame(width: Metrics.PairingSheet.code, height: Metrics.PairingSheet.code)
            }
        }
        .padding(Metrics.PairingSheet.quietZone)
        .background(Self.paper, in: shape)
        .overlay(shape.strokeBorder(.line, lineWidth: 1))
        .accessibilityElement()
        .accessibilityLabel("Pairing code")
        .accessibilityAddTraits(.isImage)
    }

    private static let ink = Color(red: 0x2B / 255, green: 0x21 / 255, blue: 0x1A / 255)
    private static let paper = Color(red: 0xFF / 255, green: 0xFB / 255, blue: 0xF2 / 255)
}

extension Metrics {
    /// The sheet that pairs an iPhone.
    enum PairingSheet {
        static let width: CGFloat = 400
        /// The code's side, and the blank border a camera needs (at least
        /// four modules).
        static let code: CGFloat = 232
        static let quietZone: CGFloat = 20
        /// As high as the code's card in every state, so the sheet keeps
        /// its size.
        static let content: CGFloat = code + 2 * quietZone
    }
}
