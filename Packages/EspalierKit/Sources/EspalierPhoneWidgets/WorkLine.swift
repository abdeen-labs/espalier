// What the widget and the Live Activity both draw with.

#if os(iOS)
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI

extension Theme {
    /// The look the app was last drawn in.
    static var shared: Theme {
        let look = SharedStore().look()
        return Theme(Look(paletteName: look?.palette, backgroundName: look?.background))
    }
}

/// A piece of work in a line: its name, its branch, and its lines.
struct WorkLine: View {
    let title: String
    let head: BranchPill?
    let counts: CountPills?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            Text(title)
                .font(PhoneFonts.text(15.5, .bold))
                .foregroundStyle(theme.text)
                .lineLimit(1)
                .layoutPriority(1)
            head
            Spacer(minLength: 0)
            counts
                .layoutPriority(2)
        }
        .accessibilityElement(children: .combine)
    }
}
#endif
