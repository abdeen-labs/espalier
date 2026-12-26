// Settings ▸ Appearance's palette and background pickers, Espalier's own
// controls: round swatches, the chosen one with the focus-ring-style accent
// ring. Each picker is one stop in the key view loop: the left and right
// arrows move the choice, and VoiceOver sees a radio group.

import EspalierCore
import SwiftUI

extension DesignPalette {
    /// The palette's name in Settings.
    var title: String {
        rawValue.prefix(1).uppercased() + rawValue.dropFirst()
    }

    /// What Settings says of the palette under its row's title: its name,
    /// and for System, whose color it is.
    var summary: String {
        self == .system ? "Your Mac's accent color" : title
    }
}

extension BackgroundTint {
    /// The tint's name in Settings.
    var title: String {
        switch self {
        case .own: "Default"
        case .neutral: "Neutral"
        case .warm: "Warm"
        case .cool: "Cool"
        case .sage: "Sage"
        case .rose: "Rose"
        case .lavender: "Lavender"
        }
    }
}

extension Theme {
    /// The palette's swatch: its accent, or White's prominent fill, as its
    /// accent is ink on light surfaces.
    var paletteSwatch: NSColor {
        palette == .white ? prominent : accent
    }

    /// The background swatch: the soft fill, an opaque surface every tint
    /// re-hues, as light draws it, its tint three times as strong, so tints
    /// this faint tell apart.
    var backgroundSwatch: NSColor {
        OKLCH.saturated(soft.resolved(in: .light), by: 3)
    }
}

extension Metrics {
    /// The palette and background pickers.
    public enum SwatchPicker {
        /// Between the swatches.
        public static let spacing: CGFloat = 10
        /// A swatch's diameter.
        public static let size: CGFloat = 20
    }
}

/// Choices as round swatches, the chosen one ringed: the palettes, or the
/// background tints.
struct SwatchPicker<Value: Hashable>: View {
    private let label: String
    private let values: [Value]
    @Binding private var selection: Value
    private let title: (Value) -> String
    private let fill: (Value) -> NSColor
    @FocusState private var isFocused: Bool
    @Environment(\.motion) private var motion

    init(_ label: String, values: [Value], selection: Binding<Value>, title: @escaping (Value) -> String, fill: @escaping (Value) -> NSColor) {
        self.label = label
        self.values = values
        _selection = selection
        self.title = title
        self.fill = fill
    }

    var body: some View {
        HStack(spacing: Metrics.SwatchPicker.spacing) {
            ForEach(values, id: \.self) { value in
                swatch(value)
            }
        }
        .padding(Metrics.FocusRing.outset)
        .focusable(interactions: .activate)
        .focused($isFocused)
        .focusEffectDisabled()
        .onKeyPress(.leftArrow) {
            move(by: -1)
        }
        .onKeyPress(.rightArrow) {
            move(by: 1)
        }
        .accessibilityRepresentation {
            Picker(label, selection: $selection) {
                ForEach(values, id: \.self) { value in
                    Text(title(value)).tag(value)
                }
            }
            .pickerStyle(.radioGroup)
        }
    }

    private func swatch(_ value: Value) -> some View {
        let isSelected = value == selection
        return Circle()
            .fill(Color(nsColor: fill(value)))
            .overlay(Circle().strokeBorder(.line, lineWidth: 1))
            .frame(width: Metrics.SwatchPicker.size, height: Metrics.SwatchPicker.size)
            .overlay {
                SelectionRing(isSelected: isSelected, isFocused: isFocused)
            }
            .contentShape(Circle())
            .onTapGesture {
                choose(value)
            }
            .tooltip(title(value))
    }

    private func move(by offset: Int) -> KeyPress.Result {
        guard let index = values.firstIndex(of: selection) else {
            return .ignored
        }
        let next = index + offset
        if values.indices.contains(next) {
            choose(values[next])
        }
        return .handled
    }

    /// Picks `value`: what the choice changes in the pane (the row's name
    /// for it, the background swatches' colors) crossfades over 0.15 s with
    /// the ring.
    private func choose(_ value: Value) {
        withMotion(motion, Motion.leave) {
            selection = value
        }
    }
}

/// The ring around the chosen swatch, drawn as the focus ring is: it fades in
/// settling from 1.04× to its size, and fades out, over 0.15 s, so a new
/// choice crossfades it from one to the other.
private struct SelectionRing: View {
    let isSelected: Bool
    let isFocused: Bool
    @Environment(\.motion) private var motion

    var body: some View {
        ZStack {
            if isSelected {
                Circle()
                    .inset(by: -Metrics.FocusRing.outset)
                    .strokeBorder(
                        Color.accent.opacity(isFocused ? 1 : Metrics.FocusRing.opacity),
                        lineWidth: Metrics.FocusRing.lineWidth
                    )
                    .transition(transition)
            }
        }
        .motion(Motion.leave, value: isSelected)
    }

    private var transition: AnyTransition {
        guard motion.animates else {
            return .identity
        }
        return .asymmetric(
            insertion: .scale(scale: Motion.focusRingScale).combined(with: .opacity),
            removal: .opacity
        )
    }
}
