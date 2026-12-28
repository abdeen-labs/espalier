// Espalier's mark, the peach, drawn as the Mac's BrandMark draws it, and the
// mark on the app icon's tile, for where the icon stands for the app.

import SwiftUI

/// The mark's geometry, on a 120-unit canvas: its paths are drawn around the
/// peach's center.
nonisolated private enum MarkGeometry {
    static let canvas: CGFloat = 120
    static let center = CGPoint(x: 60, y: 66)
    static let bounds = CGRect(x: -47, y: -42, width: 94, height: 90)

    static let body = Path { path in
        path.move(to: CGPoint(x: 2, y: -36))
        path.addCurve(to: CGPoint(x: 47, y: 2), control1: CGPoint(x: 16, y: -46), control2: CGPoint(x: 47, y: -34))
        path.addCurve(to: CGPoint(x: 0, y: 48), control1: CGPoint(x: 47, y: 30), control2: CGPoint(x: 26, y: 48))
        path.addCurve(to: CGPoint(x: -47, y: 2), control1: CGPoint(x: -26, y: 48), control2: CGPoint(x: -47, y: 30))
        path.addCurve(to: CGPoint(x: 2, y: -36), control1: CGPoint(x: -47, y: -34), control2: CGPoint(x: -12, y: -46))
        path.closeSubpath()
    }

    static let crease = Path { path in
        path.move(to: CGPoint(x: 2, y: -36))
        path.addCurve(to: CGPoint(x: -7, y: -13), control1: CGPoint(x: -3, y: -30), control2: CGPoint(x: -6, y: -22))
    }

    static let shine = Path { path in
        path.move(to: CGPoint(x: -30, y: -6))
        path.addCurve(to: CGPoint(x: -16, y: -27), control1: CGPoint(x: -30, y: -16), control2: CGPoint(x: -24, y: -24))
    }

    static let stem = Path { path in
        path.move(to: CGPoint(x: 2, y: -38))
        path.addCurve(to: CGPoint(x: 11, y: -54), control1: CGPoint(x: 2, y: -46), control2: CGPoint(x: 5, y: -51))
    }

    /// The leaf, from the stem's foot out to the left.
    static let leaf = Path { path in
        path.move(to: .zero)
        path.addCurve(to: CGPoint(x: 22, y: -20), control1: CGPoint(x: 0, y: -12), control2: CGPoint(x: 9, y: -20))
        path.addCurve(to: .zero, control1: CGPoint(x: 22, y: -8), control2: CGPoint(x: 13, y: 0))
        path.closeSubpath()
    }.applying(CGAffineTransform(translationX: 1, y: -41).rotated(by: -150 * .pi / 180).scaledBy(x: 1.45, y: 1.45))
}

/// The peach, in a square.
public struct PeachMark: View {
    private let isDark: Bool?
    @Environment(\.colorScheme) private var colorScheme

    /// - Parameter isDark: Whether it's on a dark surface; nil for the
    ///   color scheme's.
    public init(isDark: Bool? = nil) {
        self.isDark = isDark
    }

    public var body: some View {
        let isDark = isDark ?? (colorScheme == .dark)
        Canvas { context, size in
            Self.draw(in: &context, side: min(size.width, size.height), isDark: isDark)
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityHidden(true)
    }

    nonisolated private static func draw(in context: inout GraphicsContext, side: CGFloat, isDark: Bool) {
        let unit = side / MarkGeometry.canvas
        let transform = CGAffineTransform(scaleX: unit, y: unit).translatedBy(x: MarkGeometry.center.x, y: MarkGeometry.center.y)
        func stroke(_ path: Path, _ color: Color, width: CGFloat) {
            context.stroke(path.applying(transform), with: .color(color), style: StrokeStyle(lineWidth: width * unit, lineCap: .round))
        }
        func color(_ hex: UInt32, _ alpha: Double = 1) -> Color {
            RGBA(hex, alpha: alpha).color
        }

        stroke(MarkGeometry.stem, isDark ? color(0xFFF1DC) : color(0x2B2119), width: 8)
        context.fill(MarkGeometry.leaf.applying(transform), with: .color(isDark ? color(0x7FD49A) : color(0x3FA35B)))

        let body = MarkGeometry.body.applying(transform)
        let bounds = MarkGeometry.bounds.applying(transform)
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: bounds.minX + bounds.width * x, y: bounds.minY + bounds.height * y)
        }
        context.fill(body, with: .linearGradient(
            Gradient(stops: [
                .init(color: color(0xFFC98F), location: 0),
                .init(color: color(0xFF9F6B), location: 0.55),
                .init(color: color(0xFF7F5C), location: 1),
            ]),
            startPoint: point(0.15, 0.05),
            endPoint: point(0.85, 0.95)
        ))
        context.fill(body, with: .radialGradient(
            Gradient(colors: [color(0xFF5E7A, 0.75), color(0xFF5E7A, 0)]),
            center: point(0.72, 0.68),
            startRadius: 0,
            endRadius: bounds.width * 0.5
        ))
        stroke(MarkGeometry.shine, color(0xFFE6C4, 0.85), width: 5)
        stroke(MarkGeometry.crease, isDark ? color(0xD9573A) : color(0xE8603F), width: 4.5)
    }
}

/// The peach on its tile, as the app's icon is.
public struct AppIconTile: View {
    private let side: CGFloat
    private let isDark: Bool?
    @Environment(\.colorScheme) private var colorScheme

    public init(side: CGFloat, isDark: Bool? = nil) {
        self.side = side
        self.isDark = isDark
    }

    public var body: some View {
        let isDark = isDark ?? (colorScheme == .dark)
        RoundedRectangle(cornerRadius: side * 0.23, style: .continuous)
            .fill(LinearGradient(
                colors: isDark ? [RGBA(0x3A2E24).color, RGBA(0x1A1410).color] : [RGBA(0xFFFCF5).color, RGBA(0xF5E8D0).color],
                startPoint: .top,
                endPoint: .bottom
            ))
            .overlay {
                PeachMark(isDark: isDark)
                    .padding(side * 0.13)
            }
            .frame(width: side, height: side)
            .accessibilityHidden(true)
    }
}
