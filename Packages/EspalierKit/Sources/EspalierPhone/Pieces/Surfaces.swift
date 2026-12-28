// Cards, the bar at the top of a screen, and what floats over one: menus and
// questions.

#if os(iOS)
import EspalierLink
import EspalierPhoneDesign
import SwiftUI

extension View {
    /// The content on a cream card.
    func card(radius: CGFloat = 24) -> some View {
        modifier(CardSurface(radius: radius))
    }
}

private struct CardSurface: ViewModifier {
    let radius: CGFloat
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background {
                shape.fill(theme.card)
                    .shadow(color: theme.shadow[colorScheme == .dark].color, radius: 3, y: 2)
            }
            .overlay { shape.strokeBorder(theme.line, lineWidth: 1) }
            .contentShape(shape)
    }
}

/// One row's part of a card whose rows load as they're scrolled to: the
/// card's rounded top, its bottom, both, or its sides alone.
struct CardSlice: View {
    let isFirst: Bool
    let isLast: Bool
    var radius: CGFloat = 22
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = UnevenRoundedRectangle(
            topLeadingRadius: isFirst ? radius : 0, bottomLeadingRadius: isLast ? radius : 0,
            bottomTrailingRadius: isLast ? radius : 0, topTrailingRadius: isFirst ? radius : 0, style: .continuous
        )
        // The outline, drawn past an open end and clipped there.
        shape
            .fill(theme.card)
            .overlay {
                shape
                    .inset(by: 0.5)
                    .stroke(theme.line, lineWidth: 1)
                    .padding(.top, isFirst ? 0 : -2)
                    .padding(.bottom, isLast ? 0 : -2)
                    .clipped()
            }
    }
}

/// The bar at the top of a screen over Home: back, what the screen is
/// about, and its menu.
struct TopBar<Middle: View, Trailing: View>: View {
    /// Whether what scrolls under it fades out below it.
    var hasFade = true
    let back: () -> Void
    @ViewBuilder let middle: Middle
    @ViewBuilder let trailing: Trailing
    @Environment(\.theme) private var theme
    @Environment(\.verticalSizeClass) private var height

    var body: some View {
        HStack(spacing: 10) {
            RoundButton("Back", systemImage: "chevron.left", action: back)
            middle
                .frame(maxWidth: .infinity)
            ZStack { trailing }
                .frame(minWidth: 44)
        }
        .padding(.horizontal, 15)
        // Nothing keeps it off the screen's edge in landscape.
        .padding(.top, height == .compact ? 10 : 0)
        .padding(.bottom, 10)
        .background {
            VStack(spacing: 0) {
                Rectangle().fill(theme.backdrop)
                if hasFade {
                    Rectangle()
                        .fill(theme.backdrop)
                        .mask(LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom))
                        .frame(height: 10)
                }
            }
            .padding(.bottom, hasFade ? -10 : 0)
            .ignoresSafeArea(edges: .top)
            .allowsHitTesting(false)
        }
    }
}

/// A repository's name and its branch, in the top bar.
struct WorkTitle: View {
    let title: String
    let head: WorkHead?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            Text(title)
                .font(PhoneFonts.text(18.5, .bold, relativeTo: .headline))
                .foregroundStyle(theme.text)
                .lineLimit(1)
                .layoutPriority(1)
            if let head {
                BranchPill(head)
            }
        }
        // The bar stays a bar at the largest sizes.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// The fade over a list's end, behind the buttons that float there.
struct BottomFade: View {
    /// Nil to take the height there is.
    var height: CGFloat? = 130
    /// How far down it hides everything, of its height.
    var solid = 0.6
    @Environment(\.theme) private var theme

    var body: some View {
        Rectangle()
            .fill(theme.backdrop)
            .mask(LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: .black, location: solid)], startPoint: .top, endPoint: .bottom))
            .frame(height: height)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// A command in a menu.
struct MenuCommand: Identifiable {
    let title: String
    let systemImage: String
    let action: () -> Void

    var id: String { title }
}

extension View {
    /// A menu card under the top bar's trailing button.
    func menuCard(isOpen: Binding<Bool>, _ commands: [MenuCommand]) -> some View {
        modifier(MenuCardModifier(isOpen: isOpen, commands: commands))
    }
}

private struct MenuCardModifier: ViewModifier {
    @Binding var isOpen: Bool
    let commands: [MenuCommand]
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content.overlay(alignment: .topTrailing) {
            ZStack(alignment: .topTrailing) {
                if isOpen {
                    Color.clear
                        .contentShape(.rect)
                        .onTapGesture { isOpen = false }
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(commands) { command in
                            Button {
                                isOpen = false
                                command.action()
                            } label: {
                                Label(command.title, systemImage: command.systemImage)
                                    .labelStyle(MenuLabelStyle())
                            }
                            .buttonStyle(RowButtonStyle())
                        }
                    }
                    .padding(.vertical, 6)
                    .fixedSize(horizontal: true, vertical: false)
                    .clipShape(.rect(cornerRadius: 22, style: .continuous))
                    .floatingCard(radius: 22)
                    .padding(.trailing, 15)
                    .padding(.top, 54)
                    .transition(.scale(scale: 0.92, anchor: .topTrailing).combined(with: .opacity))
                    .accessibilityAddTraits(.isModal)
                    .accessibilityAction(.escape) { isOpen = false }
                }
            }
            .motion(Motion.leave, value: isOpen)
        }
    }
}

private struct MenuLabelStyle: LabelStyle {
    @Environment(\.theme) private var theme

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 12) {
            configuration.icon
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(theme.text2)
                .frame(width: 22)
            configuration.title
                .font(PhoneFonts.text(16, .medium))
                .foregroundStyle(theme.text)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .frame(minWidth: 210, alignment: .leading)
    }
}

extension View {
    /// A card that floats over the screen.
    func floatingCard(radius: CGFloat) -> some View {
        modifier(FloatingCard(radius: radius))
    }
}

private struct FloatingCard: ViewModifier {
    let radius: CGFloat
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background {
                shape.fill(theme.card)
                    .shadow(color: colorScheme == .dark ? .black.opacity(0.45) : RGBA(0x6B4A22, alpha: 0.24).color, radius: 18, y: 10)
            }
            .overlay { shape.strokeBorder(theme.line2, lineWidth: 1) }
    }
}

/// A question in a card, in the middle of the screen over a scrim.
struct QuestionCard<Buttons: View>: View {
    let title: String
    let message: String
    let cancel: () -> Void
    @ViewBuilder let buttons: Buttons
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            Rectangle()
                .fill(theme.scrim)
                .ignoresSafeArea()
                .onTapGesture(perform: cancel)
                .accessibilityHidden(true)
            ViewThatFits(in: .vertical) {
                card
                ScrollView { card }
            }
            .frame(maxWidth: 340)
            .padding(24)
        }
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, cancel)
    }

    private var card: some View {
        VStack(spacing: 0) {
            Text(title)
                .font(PhoneFonts.text(20, .heavy, relativeTo: .title3))
                .foregroundStyle(theme.text)
                .accessibilityAddTraits(.isHeader)
            Text(message)
                .font(PhoneFonts.text(15.5))
                .foregroundStyle(theme.text2)
                .padding(.top, 6)
            VStack(spacing: 10) { buttons }
                .padding(.top, 20)
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 20)
        .padding(.top, 24)
        .padding(.bottom, 18)
        .floatingCard(radius: 30)
    }
}
#endif
