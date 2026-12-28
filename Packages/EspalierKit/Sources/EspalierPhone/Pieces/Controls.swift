// The controls that hold a value: a segmented control, a file's viewed
// mark, and swatches.

#if os(iOS)
import EspalierPhoneDesign
import SwiftUI

/// Choices side by side in a capsule, the chosen one on a pillow that slides
/// to it.
struct SegmentedControl<Value: Hashable>: View {
    let label: String
    let segments: [(title: String, value: Value)]
    @Binding var selection: Value
    @Namespace private var namespace
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        HStack(spacing: 0) {
            ForEach(segments, id: \.value) { segment in
                let isSelected = segment.value == selection
                Button {
                    selection = segment.value
                } label: {
                    Text(segment.title)
                        .font(PhoneFonts.text(15.5, .semibold))
                        .foregroundStyle(isSelected ? theme.text : theme.text2)
                        .frame(maxWidth: .infinity, minHeight: 36)
                        .contentShape(.capsule)
                        .background {
                            if isSelected {
                                Capsule()
                                    .fill(theme.segment)
                                    .shadow(color: theme.shadow[colorScheme == .dark].color, radius: 3, y: 2)
                                    .matchedGeometryEffect(id: "pillow", in: namespace)
                            }
                        }
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
        .padding(3)
        .background(ThemeColor(light: theme.backdrop.light.mixed(with: theme.line2.light, 0.55), dark: theme.field.dark), in: .capsule)
        .motion(Motion.arrive, value: selection)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
        .sensoryFeedback(.selection, trigger: selection)
    }
}

/// A file's viewed mark: a ring that fills with a check.
struct ViewedCircle: View {
    let isOn: Bool
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 24
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            Circle()
                .strokeBorder(theme.line2, lineWidth: 2)
                .opacity(isOn ? 0 : 1)
            Circle()
                .fill(theme.added)
                .overlay {
                    Image(systemName: "checkmark")
                        .font(.system(size: side * 0.5, weight: .bold))
                        .foregroundStyle(theme.card)
                }
                .scaleEffect(isOn || reduceMotion ? 1 : 0.4)
                .opacity(isOn ? 1 : 0)
        }
        .frame(width: side, height: side)
        .animation(reduceMotion ? nil : .spring(duration: 0.25, bounce: 0.4), value: isOn)
    }
}

/// Choices as round swatches, the chosen one ringed.
struct SwatchPicker<Value: Hashable>: View {
    let label: String
    let values: [Value]
    @Binding var selection: Value
    let title: (Value) -> String
    let fill: (Value) -> ThemeColor
    @Environment(\.theme) private var theme

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 38), spacing: 0)], alignment: .leading, spacing: 4) {
            ForEach(values, id: \.self) { value in
                let isSelected = value == selection
                Button {
                    selection = value
                } label: {
                    Circle()
                        .fill(fill(value))
                        .overlay { Circle().strokeBorder(theme.line2, lineWidth: 1) }
                        .frame(width: 30, height: 30)
                        .overlay {
                            if isSelected {
                                Circle()
                                    .strokeBorder(theme.accent, lineWidth: 2.5)
                                    .padding(-5)
                                    .transition(.scale(scale: 1.06).combined(with: .opacity))
                            }
                        }
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(title(value))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
        // The swatches' own edges line up with the text above them.
        .padding(.horizontal, -5)
        .motion(Motion.leave, value: selection)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
        .sensoryFeedback(.selection, trigger: selection)
    }
}
#endif
