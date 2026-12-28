// Espalier's buttons on the iPhone: pillows that stand on a lip and sink
// onto it as they're pressed.

#if os(iOS)
import EspalierPhoneDesign
import SwiftUI

/// The big button of a screen: a capsule in the prominent fill.
struct PillowButtonStyle: ButtonStyle {
    enum Kind {
        case prominent, quiet, destructive
    }

    var kind: Kind = .prominent
    var height: CGFloat = 50
    /// Whether it takes the width there is.
    var fills = true
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var isEnabled

    static let lip: CGFloat = 3

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(PhoneFonts.text(height < 46 ? 15.5 : 17, kind == .quiet ? .semibold : .bold))
            .multilineTextAlignment(.center)
            .foregroundStyle(textColor)
            .padding(.horizontal, height < 46 ? 17 : 22)
            .padding(.vertical, 8)
            .frame(maxWidth: fills ? .infinity : nil, minHeight: height)
            .modifier(PillowSurface(
                fill: fill, lip: lipColor, ring: kind == .quiet ? theme.line2 : nil,
                isPressed: configuration.isPressed, shape: RoundedRectangle(cornerRadius: height / 2, style: .continuous)
            ))
            .opacity(isEnabled ? 1 : 0.5)
    }

    private var fill: ThemeColor {
        switch kind {
        case .prominent: theme.prominent
        case .quiet: theme.control
        case .destructive: theme.destructive
        }
    }

    private var lipColor: ThemeColor {
        switch kind {
        case .prominent: theme.lip
        case .quiet: theme.line2
        case .destructive: theme.destructiveLip
        }
    }

    private var textColor: ThemeColor {
        switch kind {
        case .prominent: theme.prominentText
        case .quiet: theme.text
        case .destructive: ThemeColor(0xFFFFFF, 0xFFFFFF)
        }
    }
}

extension ButtonStyle where Self == PillowButtonStyle {
    static var pillow: PillowButtonStyle { PillowButtonStyle() }
    static var quietPillow: PillowButtonStyle { PillowButtonStyle(kind: .quiet) }

    /// A small quiet capsule, as wide as its label.
    static var quietCapsule: PillowButtonStyle { PillowButtonStyle(kind: .quiet, height: 40, fills: false) }
}

/// A fill standing on its lip.
private struct PillowSurface<Outline: InsettableShape>: ViewModifier {
    let fill: ThemeColor
    let lip: ThemeColor
    let ring: ThemeColor?
    let isPressed: Bool
    let shape: Outline
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content
            .background {
                shape.fill(fill)
                    .overlay { if let ring { shape.strokeBorder(ring, lineWidth: 1) } }
                    .overlay { shape.fill(.black.opacity(isPressed ? 0.08 : 0)) }
            }
            .offset(y: isPressed ? PillowButtonStyle.lip * 0.7 : 0)
            .background { shape.fill(lip).offset(y: PillowButtonStyle.lip) }
            .padding(.bottom, PillowButtonStyle.lip)
            .contentShape(shape)
            // A press shows at once and eases back.
            .animation(isPressed || reduceMotion ? nil : Motion.curve(Motion.leave), value: isPressed)
    }
}

/// A round button with a symbol.
struct RoundButton: View {
    let title: String
    let systemImage: String
    var side: CGFloat = 44
    let action: () -> Void

    init(_ title: String, systemImage: String, side: CGFloat = 44, action: @escaping () -> Void) {
        self.title = title
        self.systemImage = systemImage
        self.side = side
        self.action = action
    }

    var body: some View {
        Button(title, systemImage: systemImage, action: action)
            .buttonStyle(RoundButtonStyle(side: side))
            .accessibilityShowsLargeContentViewer {
                Label(title, systemImage: systemImage)
            }
    }
}

private struct RoundButtonStyle: ButtonStyle {
    let side: CGFloat
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .labelStyle(.iconOnly)
            .font(.system(size: 17, weight: .semibold))
            .foregroundStyle(theme.text)
            .opacity(isEnabled ? 1 : 0.35)
            .frame(width: side, height: side)
            .modifier(PillowSurface(fill: theme.control, lip: theme.line2, ring: theme.line2, isPressed: configuration.isPressed, shape: Circle()))
    }
}

/// A card that's pressed as a whole.
struct CardButtonStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.98 : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(configuration.isPressed || reduceMotion ? nil : Motion.curve(Motion.leave), value: configuration.isPressed)
    }
}

/// A row in a card: it tints while it's pressed.
struct RowButtonStyle: ButtonStyle {
    @Environment(\.theme) private var theme

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(.rect)
            .background(theme.field.opacity(configuration.isPressed ? 1 : 0))
    }
}
#endif
