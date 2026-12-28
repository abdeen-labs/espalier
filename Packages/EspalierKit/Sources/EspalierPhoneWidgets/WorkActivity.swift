// The Live Activity: the Lock Screen card and the Dynamic Island.

#if os(iOS)
import ActivityKit
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import WidgetKit

/// The Live Activity while work changes on the Mac: a card on the Lock
/// Screen, and the Dynamic Island. It opens what the push sealed as it
/// draws; if it can't, it says only that work is changing.
public struct WorkActivity: Widget {
    public init() {}

    public var body: some WidgetConfiguration {
        ActivityConfiguration(for: WorkActivityAttributes.self) { context in
            let state = ActivityReading(context.state.sealed, isStale: context.isStale)
            LockScreenCard(state: state)
                .environment(\.theme, state.theme)
                .activityBackgroundTint(state.theme.card.dark.opacity(0.72).color)
                .activitySystemActionForegroundColor(state.theme.text.dark.color)
                .widgetURL(state.url)
        } dynamicIsland: { context in
            let state = ActivityReading(context.state.sealed, isStale: context.isStale)
            let theme = state.theme
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    IslandTitle(state: state)
                        .modifier(IslandLook(theme: theme))
                }
                DynamicIslandExpandedRegion(.trailing) {
                    IslandPlace(state: state)
                        .modifier(IslandLook(theme: theme))
                }
                DynamicIslandExpandedRegion(.bottom) {
                    ActivityRows(state: state, spacing: 7)
                        .padding(.horizontal, 4)
                        .padding(.top, 4)
                        .modifier(IslandLook(theme: theme))
                }
            } compactLeading: {
                PeachMark(isDark: true)
                    .frame(width: 22, height: 22)
                    .padding(.leading, 2)
            } compactTrailing: {
                IslandCount(state: state)
                    .modifier(IslandLook(theme: theme))
            } minimal: {
                PeachMark(isDark: true)
                    .frame(width: 20, height: 20)
            }
            .widgetURL(state.url)
            .keylineTint(theme.accent.dark.color)
        }
    }
}

/// What the activity says now.
struct ActivityReading {
    let content: EspalierLink.ActivityContent?
    let isStale: Bool
    let theme = Theme.shared

    init(_ sealed: String, isStale: Bool) {
        self.init(PushReading.activity(sealed, key: SharedStore().pushKey()), isStale: isStale)
    }

    init(_ content: EspalierLink.ActivityContent?, isStale: Bool) {
        self.content = content
        self.isStale = isStale
    }

    var title: String {
        guard let content else {
            return isStale ? "Work was changing" : "Work is changing"
        }
        return isStale
            ? "\(content.changingCount) \(content.changingCount == 1 ? "was" : "were") changing"
            : content.changingCount == 0 ? "All quiet" : "\(content.changingCount) changing now"
    }

    /// The title in the few letters that fit beside the camera.
    var shortTitle: String {
        guard let content else {
            return isStale ? "Changed" : "Changing"
        }
        return isStale
            ? "\(content.changingCount) changed"
            : content.changingCount == 0 ? "All quiet" : "\(content.changingCount) changing"
    }

    /// Which Mac, or once it's out of date, when it was so.
    var place: String {
        guard let content else {
            return "Your Mac"
        }
        return isStale ? content.asOf.formatted(date: .omitted, time: .shortened) : content.macName
    }

    /// A tap opens the work when there's one, and the app otherwise.
    var url: URL? {
        guard let content, content.rows.count == 1 else {
            return nil
        }
        return WorkLink.url(for: content.rows[0].id)
    }
}

struct LockScreenCard: View {
    let state: ActivityReading
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 9) {
                AppIconTile(side: 26, isDark: true)
                Text(state.title)
                    .font(PhoneFonts.text(16, .bold))
                    .foregroundStyle(theme.text)
                    .contentTransition(.numericText())
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(state.place)
                    .font(PhoneFonts.text(14))
                    .foregroundStyle(theme.text2)
            }
            .lineLimit(1)
            ActivityRows(state: state, spacing: 8)
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 14)
        .environment(\.colorScheme, .dark)
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
    }
}

struct ActivityRows: View {
    let state: ActivityReading
    let spacing: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        if let content = state.content {
            VStack(spacing: spacing) {
                ForEach(content.rows.prefix(EspalierLink.ActivityContent.rowLimit)) { row in
                    WorkLine(title: row.title, head: row.head.map { BranchPill($0) }, counts: row.changes.map { CountPills($0, spacing: 4) })
                }
            }
            .opacity(state.isStale ? 0.6 : 1)
        } else {
            Text("Open Espalier to view changes.")
                .font(PhoneFonts.text(15))
                .foregroundStyle(theme.text2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// The expanded island's title, beside the camera.
struct IslandTitle: View {
    let state: ActivityReading
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            PeachMark(isDark: true)
                .frame(width: 24, height: 24)
            Text(state.shortTitle)
                .font(PhoneFonts.text(16, .bold))
                .foregroundStyle(theme.text)
                .lineLimit(1)
                .minimumScaleFactor(0.75)
                .accessibilityLabel(state.title)
        }
        .padding(.leading, 4)
    }
}

struct IslandPlace: View {
    let state: ActivityReading
    @Environment(\.theme) private var theme

    var body: some View {
        Text(state.place)
            .font(PhoneFonts.text(14))
            .foregroundStyle(theme.text2)
            .lineLimit(1)
            .minimumScaleFactor(0.75)
            .padding(.trailing, 4)
    }
}

/// How much is changing, beside the island.
struct IslandCount: View {
    let state: ActivityReading
    @Environment(\.theme) private var theme

    var body: some View {
        Group {
            if let content = state.content {
                Text(content.changingCount.formatted())
                    .contentTransition(.numericText())
                    .accessibilityLabel(state.title)
            } else {
                Image(systemName: "pencil.and.scribble")
                    .accessibilityLabel(state.title)
            }
        }
        .font(PhoneFonts.text(16, .bold))
        .foregroundStyle(state.isStale ? theme.text2 : theme.accent)
        .padding(.trailing, 4)
    }
}

/// The island is dark in light too.
struct IslandLook: ViewModifier {
    let theme: Theme

    func body(content: Content) -> some View {
        content
            .environment(\.theme, theme)
            .environment(\.colorScheme, .dark)
            .dynamicTypeSize(...DynamicTypeSize.large)
    }
}
#endif
