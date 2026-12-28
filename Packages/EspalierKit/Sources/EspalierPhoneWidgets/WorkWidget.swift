// The Home Screen and Lock Screen widget.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import WidgetKit

/// The last board the app had, on the Home Screen and the Lock Screen.
public struct WorkWidget: Widget {
    public init() {}

    public var body: some WidgetConfiguration {
        StaticConfiguration(kind: "work", provider: SummaryProvider()) { entry in
            FamilyReader(entry: entry)
                .environment(\.theme, .shared)
                .containerBackground(for: .widget) { Rectangle().fill(Theme.shared.card) }
        }
        .configurationDisplayName("Work on Your Mac")
        .description("See active changes and items needing attention on your Mac.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryRectangular, .accessoryCircular, .accessoryInline])
    }
}

struct SummaryEntry: TimelineEntry {
    let date: Date
    let summary: SharedSummary?
    /// Whether it's old enough that nothing in it passes for now.
    var isPast = false
}

struct SummaryProvider: TimelineProvider {
    /// How long a summary passes for what's happening now.
    private static let freshness: TimeInterval = 5 * 60

    func placeholder(in context: Context) -> SummaryEntry {
        SummaryEntry(date: .now, summary: nil)
    }

    func getSnapshot(in context: Context, completion: @escaping (SummaryEntry) -> Void) {
        completion(entries()[0])
    }

    /// The app asks for a new one each time the board changes.
    func getTimeline(in context: Context, completion: @escaping (Timeline<SummaryEntry>) -> Void) {
        completion(Timeline(entries: entries(), policy: .never))
    }

    private func entries() -> [SummaryEntry] {
        guard let summary = SharedStore().summary() else {
            return [SummaryEntry(date: .now, summary: nil)]
        }
        let end = summary.asOf.addingTimeInterval(Self.freshness)
        guard !summary.isAway, end > .now else {
            return [SummaryEntry(date: .now, summary: summary, isPast: true)]
        }
        return [SummaryEntry(date: .now, summary: summary), SummaryEntry(date: end, summary: summary, isPast: true)]
    }
}

private struct FamilyReader: View {
    let entry: SummaryEntry
    @Environment(\.widgetFamily) private var family

    var body: some View {
        WorkWidgetView(entry: entry, family: family)
    }
}

struct WorkWidgetView: View {
    let entry: SummaryEntry
    let family: WidgetFamily
    @Environment(\.theme) private var theme

    var body: some View {
        if let summary = entry.summary {
            switch family {
            case .accessoryInline:
                Text(title(summary))
            case .accessoryCircular:
                ZStack {
                    AccessoryWidgetBackground()
                    VStack(spacing: -1) {
                        Text((entry.isPast ? summary.needsYouCount : summary.changingCount).formatted())
                            .font(PhoneFonts.text(24, .heavy))
                        Image(systemName: entry.isPast ? "exclamationmark" : "pencil.and.scribble")
                            .font(.system(size: 11, weight: .bold))
                    }
                }
                .accessibilityElement()
                .accessibilityLabel(title(summary))
            case .accessoryRectangular:
                VStack(alignment: .leading, spacing: 1) {
                    Text(title(summary))
                        .font(PhoneFonts.text(16, .bold))
                    ForEach(rows(summary).prefix(2)) { row in
                        Text([row.title, row.head?.name].compactMap(\.self).joined(separator: "  "))
                            .font(PhoneFonts.text(14, .medium))
                            .opacity(0.8)
                    }
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            case .systemSmall:
                small(summary)
            default:
                medium(summary)
            }
        } else {
            switch family {
            case .accessoryInline: Text("Espalier")
            case .accessoryCircular: Image(systemName: "laptopcomputer.and.iphone").font(.title3)
            default:
                Text(family == .accessoryRectangular ? "Open Espalier to sync." : "Open Espalier to view repositories from your Mac.")
                    .font(PhoneFonts.text(15))
                    .foregroundStyle(theme.text2)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
        }
    }

    private func title(_ summary: SharedSummary) -> String {
        guard entry.isPast, !summary.isAway else {
            return summary.title
        }
        return summary.needsYouCount > 0 ? "\(summary.needsYouCount) \(summary.needsYouCount == 1 ? "needs" : "need") you" : "\(summary.changingCount) were changing"
    }

    /// What needs the user leads once nothing passes for changing now, as
    /// the title does.
    private func rows(_ summary: SharedSummary) -> [SharedSummary.Row] {
        entry.isPast ? summary.rows.filter(\.state.needsUser) + summary.rows.filter { !$0.state.needsUser } : summary.rows
    }

    private func time(_ summary: SharedSummary) -> some View {
        Text(summary.asOf, format: .dateTime.hour().minute())
            .font(PhoneFonts.text(13))
            .foregroundStyle(theme.text3)
    }

    private func small(_ summary: SharedSummary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title(summary))
                .font(PhoneFonts.text(21, .heavy))
                .foregroundStyle(theme.text)
                .lineLimit(2)
                .minimumScaleFactor(0.8)
            Spacer(minLength: 6)
            VStack(alignment: .leading, spacing: 4) {
                ForEach(rows(summary).prefix(3)) { row in
                    HStack(spacing: 7) {
                        Circle()
                            .fill(row.head.map { theme.tone($0.tone) } ?? theme.text3)
                            .frame(width: 8, height: 8)
                        Text(row.title)
                            .font(PhoneFonts.text(14, .semibold))
                            .foregroundStyle(theme.text)
                            .lineLimit(1)
                    }
                }
            }
            Spacer(minLength: 6)
            time(summary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .dynamicTypeSize(...DynamicTypeSize.large)
        .widgetURL(summary.rows.count == 1 ? WorkLink.url(for: summary.rows[0].id) : nil)
    }

    private func medium(_ summary: SharedSummary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                Text(title(summary))
                    .font(PhoneFonts.text(18, .heavy))
                    .foregroundStyle(theme.text)
                Spacer(minLength: 8)
                time(summary)
            }
            .lineLimit(1)
            Spacer(minLength: 6)
            VStack(spacing: 7) {
                ForEach(rows(summary).prefix(3)) { row in
                    Link(destination: WorkLink.url(for: row.id)) {
                        WorkLine(title: row.title, head: row.head.map { BranchPill($0, size: 13) }, counts: row.changes.map { CountPills($0, spacing: 4) })
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}
#endif
