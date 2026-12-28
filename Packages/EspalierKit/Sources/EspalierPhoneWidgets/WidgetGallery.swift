// The widgets and the Live Activity's views together, for looking at them
// inside the app: a screenshot leaves the Dynamic Island out.

#if os(iOS) && DEBUG
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI
import WidgetKit

public struct WidgetGallery: View {
    public enum Page {
        case activity, widgets
    }

    let page: Page
    let content: EspalierLink.ActivityContent
    let summary: SharedSummary
    @Environment(\.theme) private var theme

    public init(_ page: Page, content: EspalierLink.ActivityContent, summary: SharedSummary) {
        self.page = page
        self.content = content
        self.summary = summary
    }

    public var body: some View {
        VStack(spacing: 18) {
            switch page {
            case .activity:
                let live = ActivityReading(content, isStale: false)
                card(live)
                card(ActivityReading(content, isStale: true))
                card(ActivityReading(nil, isStale: false))
                expanded(live)
                expanded(ActivityReading(content, isStale: true))
                HStack(spacing: 14) {
                    compact(live)
                    PeachMark(isDark: true)
                        .frame(width: 20, height: 20)
                        .frame(width: 37, height: 37)
                        .background(.black, in: .circle)
                }
            case .widgets:
                HStack(spacing: 18) {
                    home(.systemSmall, SummaryEntry(date: .now, summary: summary), width: 170)
                    home(.systemSmall, SummaryEntry(date: .now, summary: nil), width: 170)
                }
                home(.systemMedium, SummaryEntry(date: .now, summary: summary), width: 364)
                home(.systemMedium, SummaryEntry(date: .now, summary: summary, isPast: true), width: 364)
                HStack(spacing: 18) {
                    WorkWidgetView(entry: SummaryEntry(date: .now, summary: summary), family: .accessoryRectangular)
                        .frame(width: 172, height: 76)
                    WorkWidgetView(entry: SummaryEntry(date: .now, summary: summary), family: .accessoryCircular)
                        .frame(width: 76, height: 76)
                }
                .foregroundStyle(.white)
                .padding(16)
                .background(.black.opacity(0.7), in: .rect(cornerRadius: 24))
            }
        }
        .padding(.top, 70)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(LinearGradient(colors: [.indigo, .orange], startPoint: .top, endPoint: .bottom))
        .ignoresSafeArea()
    }

    private func card(_ state: ActivityReading) -> some View {
        LockScreenCard(state: state)
            .environment(\.theme, theme)
            .background(theme.card.dark.opacity(0.72).color, in: .rect(cornerRadius: 26))
            .padding(.horizontal, 12)
    }

    private func expanded(_ state: ActivityReading) -> some View {
        VStack(spacing: 4) {
            HStack(spacing: 0) {
                IslandTitle(state: state)
                    .frame(maxWidth: .infinity, alignment: .leading)
                // The camera's place, which nothing can be in.
                Capsule()
                    .fill(.white.opacity(0.12))
                    .frame(width: 104, height: 30)
                IslandPlace(state: state)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            ActivityRows(state: state, spacing: 7)
                .padding(.horizontal, 4)
                .padding(.top, 4)
        }
        .modifier(IslandLook(theme: theme))
        .padding(20)
        .background(.black, in: .rect(cornerRadius: 42))
        .padding(.horizontal, 12)
    }

    private func compact(_ state: ActivityReading) -> some View {
        HStack(spacing: 0) {
            PeachMark(isDark: true)
                .frame(width: 22, height: 22)
                .padding(.leading, 2)
            Spacer()
            IslandCount(state: state)
                .modifier(IslandLook(theme: theme))
        }
        .padding(.horizontal, 6)
        .frame(width: 230, height: 37)
        .background(.black, in: .capsule)
    }

    private func home(_ family: WidgetFamily, _ entry: SummaryEntry, width: CGFloat) -> some View {
        WorkWidgetView(entry: entry, family: family)
            .padding(16)
            .frame(width: width, height: 170)
            .background(theme.card, in: .rect(cornerRadius: 26))
    }
}
#endif
