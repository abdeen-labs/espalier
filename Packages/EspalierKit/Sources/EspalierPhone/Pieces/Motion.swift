// The app's motion: the Mac's one ease-out curve and its durations. Nothing
// moves with Reduce Motion on.

#if os(iOS)
import SwiftUI

enum Motion {
    /// What arrives or moves.
    static let arrive = 0.22
    /// What leaves or swaps.
    static let leave = 0.15

    static func curve(_ duration: Double) -> Animation {
        .timingCurve(0.2, 0, 0, 1, duration: duration)
    }
}

extension View {
    /// Animates changes of `value` on the curve, unless motion is reduced.
    func motion(_ duration: Double, value: some Equatable) -> some View {
        modifier(MotionModifier(duration: duration, value: value))
    }
}

private struct MotionModifier<Value: Equatable>: ViewModifier {
    let duration: Double
    let value: Value
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content.animation(reduceMotion ? nil : Motion.curve(duration), value: value)
    }
}
#endif
