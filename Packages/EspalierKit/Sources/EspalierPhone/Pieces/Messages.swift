// Empty and failed states: a symbol on a soft tile of its color, two fainter
// tiles tilted behind it, a bold title, a sentence, and what helps, as the
// Mac's CenteredMessage has them. And the arc that turns while work runs.

#if os(iOS)
import EspalierPhoneDesign
import SwiftUI

struct CenteredMessage<Actions: View>: View {
    /// How the tiles behind sit: from the front tile's center and their
    /// size, as fractions of its side, and their tilt in degrees.
    enum Tiles {
        /// Something to wait for, dropping in.
        case drop
        /// All done, rising.
        case rise
        /// Something broke, fallen over.
        case tumble
        /// Something missing, to either side.
        case fan

        var ghosts: [(x: CGFloat, y: CGFloat, scale: CGFloat, angle: Double)] {
            switch self {
            case .drop: [(-0.26, -0.4, 0.72, -12), (0.3, -0.72, 0.5, 14)]
            case .rise: [(-0.54, -0.14, 0.7, -16), (0.5, -0.36, 0.54, 18)]
            case .tumble: [(-0.6, 0.2, 0.68, -34), (0.62, 0.13, 0.78, 22)]
            case .fan: [(-0.5, 0.06, 0.82, -14), (0.5, 0.06, 0.82, 14)]
            }
        }
    }

    let title: String
    let message: String
    let systemImage: String
    let tint: ThemeColor
    let tiles: Tiles
    @ViewBuilder let actions: Actions
    @Environment(\.theme) private var theme

    private static var side: CGFloat { 72 }

    var body: some View {
        VStack(spacing: 0) {
            tileStack
            Text(title)
                .font(PhoneFonts.text(22, .heavy, relativeTo: .title2))
                .foregroundStyle(theme.text)
                .padding(.top, 22)
                .accessibilityAddTraits(.isHeader)
            Text(message)
                .font(PhoneFonts.text(16))
                .foregroundStyle(theme.text2)
                .padding(.top, 5)
            actions
                .padding(.top, 20)
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: 320)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
    }

    private var tileStack: some View {
        let side = Self.side
        return ZStack {
            ForEach(Array(tiles.ghosts.enumerated()), id: \.offset) { _, ghost in
                tile(side * ghost.scale, opacity: 0.08)
                    .rotationEffect(.degrees(ghost.angle))
                    .offset(x: side * ghost.x, y: side * ghost.y)
            }
            tile(side, opacity: 0.16)
                .background(theme.backdrop, in: .rect(cornerRadius: side * 0.3, style: .continuous))
                .overlay {
                    Image(systemName: systemImage)
                        .font(.system(size: side * 0.42, weight: .semibold))
                        .foregroundStyle(tint)
                }
                .rotationEffect(.degrees(tiles == .tumble ? -6 : 0))
        }
        .frame(height: side)
        .padding(.top, side * 0.5)
        .accessibilityHidden(true)
    }

    private func tile(_ side: CGFloat, opacity: Double) -> some View {
        RoundedRectangle(cornerRadius: side * 0.3, style: .continuous)
            .fill(tint.alpha(opacity, opacity))
            .frame(width: side, height: side)
    }
}

extension CenteredMessage where Actions == EmptyView {
    init(title: String, message: String, systemImage: String, tint: ThemeColor, tiles: Tiles) {
        self.init(title: title, message: message, systemImage: systemImage, tint: tint, tiles: tiles) { EmptyView() }
    }
}

/// An arc that turns while something is on its way. It stands still, and
/// fades in and out instead, with Reduce Motion on.
struct ArcSpinner: View {
    var size: CGFloat = 26
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation) { context in
            let turn = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.9) / 0.9
            let breath = 0.6 + 0.4 * cos(context.date.timeIntervalSinceReferenceDate * 2)
            Circle()
                .trim(from: 0, to: 0.7)
                .stroke(theme.accent, style: StrokeStyle(lineWidth: size * 0.13, lineCap: .round))
                .rotationEffect(.degrees(reduceMotion ? -90 : turn * 360))
                .opacity(reduceMotion ? breath : 1)
        }
        .padding(size * 0.065)
        .frame(width: size, height: size)
        .accessibilityLabel("In progress")
    }
}

/// A soft banner: a symbol, a bold line, and a sentence, on a faint tint.
struct SoftBanner<Accessory: View>: View {
    let title: String
    let message: String
    let systemImage: String
    let tint: ThemeColor
    @ViewBuilder let accessory: Accessory
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(tint)
                .frame(minWidth: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(PhoneFonts.text(16, .bold))
                    .foregroundStyle(theme.text)
                Text(message)
                    .font(PhoneFonts.text(14.5, relativeTo: .subheadline))
                    .foregroundStyle(theme.text2)
                accessory
                    .padding(.top, 10)
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 13)
        .background(theme.card.mixed(with: tint, light: 0.11, dark: 0.13), in: .rect(cornerRadius: 22, style: .continuous))
        .accessibilityElement(children: .contain)
    }
}

extension SoftBanner where Accessory == EmptyView {
    init(title: String, message: String, systemImage: String, tint: ThemeColor) {
        self.init(title: title, message: message, systemImage: systemImage, tint: tint) { EmptyView() }
    }
}
#endif
