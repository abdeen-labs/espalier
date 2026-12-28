// The menu bar item's card: the work changing now with its lines, what needs
// the user, the paired iPhones, and Open and Quit.

import EspalierCore
import GitKit
import SwiftUI

/// What the card's rows do.
enum MenuBarAction {
    case open(WorktreeKey)
    case showHome
    case openEspalier
    case quit
}

/// The line counts the card shows, kept between openings.
@MainActor @Observable
final class MenuBarModel {
    private(set) var counts: [WorktreeKey: WorkLineCounts] = [:]
    @ObservationIgnored private let app: AppModel

    init(app: AppModel) {
        self.app = app
    }

    /// Counts the lines of the work changing now, one piece at a time,
    /// until it's cancelled.
    func loadCounts(_ keys: [WorktreeKey]) async {
        for piece in app.board.inProgress where keys.contains(piece.id) {
            let loaded = await app.loadLineCounts(of: piece)
            guard !Task.isCancelled else {
                return
            }
            counts[piece.id] = loaded
        }
    }
}

/// What the card shows.
struct MenuBarContent: Equatable {
    /// The most rows a section shows.
    static let rowLimit = 5

    var inProgress: [HomeProgressRow]
    var needsYou: [HomeCard]
    var isStatusOff = false
    var isChecking = false

    init(_ home: HomeContent) {
        inProgress = home.inProgress
        needsYou = home.cards
        isStatusOff = home.isStatusOff
        isChecking = home.checkingCount > 0
    }

    /// The rows changing now, whose lines are counted.
    var changing: [WorktreeKey] {
        inProgress.prefix(Self.rowLimit).compactMap { row in
            if case .changingNow = row.phase { row.id } else { nil }
        }
    }
}

/// The card, following the app.
struct MenuBarMenu: View {
    let app: AppModel
    let model: MenuBarModel
    let perform: (MenuBarAction) -> Void

    /// What the counts are loaded again for: the work changing, and when
    /// each last changed.
    private struct Load: Equatable {
        var keys: [WorktreeKey]
        var times: [Date?]
    }

    var body: some View {
        let board = app.board
        let content = MenuBarContent(HomeContent.make(board: board, branchColor: { _, branch in
            TrackPalette.color(forBranch: branch, isCurrent: false, isDefault: false)
        }))
        let changing = content.changing
        let times = board.inProgress.filter { changing.contains($0.id) }.map(\.lastChanged)
        let preferences = app.preferences
        MenuBarCard(content: content, counts: model.counts, phones: app.phone.phones, perform: perform)
            .task(id: Load(keys: changing, times: times)) {
                await model.loadCounts(changing)
            }
            .environment(\.numberFormat, preferences.numberFormat)
            .environment(\.dateTimeFormatting, DateTimeFormatting(
                preferAbsoluteDates: preferences.preferAbsoluteDates,
                dateFormat: preferences.dateFormat,
                timeFormat: preferences.timeFormat
            ))
    }
}

/// The card's drawing.
struct MenuBarCard: View {
    let content: MenuBarContent
    let counts: [WorktreeKey: WorkLineCounts]
    let phones: [PairedPhone]
    var perform: (MenuBarAction) -> Void = { _ in }
    @Environment(\.numberFormat) private var numberFormat

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if content.inProgress.isEmpty, content.needsYou.isEmpty {
                Text(emptyMessage)
                    .font(Typography.row)
                    .foregroundStyle(.text2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, Metrics.MenuBar.rowPadding)
                    .padding(.vertical, Metrics.insetSmall)
            }
            section("In Progress", content.inProgress) { row in
                workRow(row.id, title: row.title, owner: row.owner, branch: row.branch) {
                    if case .changingNow = row.phase {
                        if let counts = counts[row.id] {
                            LineCountPills(added: counts.added, deleted: counts.deleted)
                        }
                    } else {
                        status(row.phase.mark, row.phase.title)
                    }
                }
            }
            section("Needs You", content.needsYou) { card in
                workRow(card.id, title: card.title, owner: card.owner, branch: card.branch) {
                    status(card.headline.mark, card.headline.title(numberFormat))
                }
            }
            divider
            ForEach(phones) { phone in
                HStack(spacing: Metrics.insetSmall) {
                    Image(systemName: "iphone")
                        .frame(width: Metrics.symbolWidth)
                        .accessibilityHidden(true)
                    Text(phone.name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: Metrics.insetSmall)
                    Text(phoneStatus(phone))
                        .foregroundStyle(.text3)
                        .lineLimit(1)
                        .layoutPriority(1)
                }
                .font(Typography.row)
                .foregroundStyle(.text2)
                .padding(.horizontal, Metrics.MenuBar.rowPadding)
                .frame(height: Metrics.MenuBar.rowHeight)
                .accessibilityElement(children: .combine)
            }
            if !phones.isEmpty {
                divider
            }
            commandRow("Open Espalier", .openEspalier)
            commandRow("Quit Espalier", .quit)
        }
        .padding(Metrics.MenuBar.inset)
        .frame(width: Metrics.MenuBar.width)
    }

    private var emptyMessage: String {
        if content.isStatusOff {
            "Turn on status icons in Settings \u{25B8} Advanced to see repository activity here."
        } else if content.isChecking {
            "Checking repositories\u{2026}"
        } else {
            "No current activity."
        }
    }

    @ViewBuilder
    private func section<Row: Identifiable>(_ title: String, _ rows: [Row], @ViewBuilder row: @escaping (Row) -> some View) -> some View {
        if !rows.isEmpty {
            SectionLabel(title)
                .padding(.horizontal, Metrics.MenuBar.rowPadding)
                .padding(.top, Metrics.insetSmall)
                .padding(.bottom, Metrics.grid)
            ForEach(rows.prefix(MenuBarContent.rowLimit)) { row($0) }
            let more = rows.count - MenuBarContent.rowLimit
            if more > 0 {
                MenuBarRow {
                    perform(.showHome)
                } label: {
                    Text("\(formatCount(more, numberFormat)) more")
                        .font(Typography.row)
                        .foregroundStyle(.text2)
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private func workRow(
        _ key: WorktreeKey,
        title: String,
        owner: String?,
        branch: HomeBranchLabel?,
        @ViewBuilder trailing: () -> some View
    ) -> some View {
        let trailing = trailing()
        return MenuBarRow {
            perform(.open(key))
        } label: {
            HomeRepositoryTitle(title: title, owner: owner, font: Typography.row.weight(.bold))
            if let branch {
                HomeBranchView(branch: branch, size: .small)
            }
            Spacer(minLength: Metrics.grid)
            trailing
                .fixedSize()
                .layoutPriority(1)
        }
    }

    private func status(_ mark: WorkMark, _ title: String) -> some View {
        HStack(spacing: Metrics.grid) {
            Image(systemName: mark.systemImage)
                .foregroundStyle(Color(espalier: mark.color))
                .accessibilityHidden(true)
            Text(title)
                .foregroundStyle(.text2)
        }
        .font(Typography.secondary)
        .lineLimit(1)
    }

    private func phoneStatus(_ phone: PairedPhone) -> String {
        switch phone.status {
        case .connected: "Connected"
        case .away: "Not connected"
        case .macOffline: "Offline"
        }
    }

    private func commandRow(_ title: String, _ action: MenuBarAction) -> some View {
        MenuBarRow {
            perform(action)
        } label: {
            Text(title)
                .font(Typography.row)
                .foregroundStyle(.text)
            Spacer(minLength: 0)
        }
    }

    private var divider: some View {
        Hairline()
            .padding(.horizontal, Metrics.MenuBar.rowPadding)
            .padding(.vertical, Metrics.MenuBar.inset)
    }
}

/// A row that acts on a click, tinted while the pointer is on it.
private struct MenuBarRow<Label: View>: View {
    let action: () -> Void
    @ViewBuilder let label: Label
    @State private var isHovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Metrics.MenuBar.rowRadius, style: .continuous)
        Button(action: action) {
            HStack(spacing: Metrics.insetSmall) {
                label
            }
            .padding(.horizontal, Metrics.MenuBar.rowPadding)
            .frame(maxWidth: .infinity, minHeight: Metrics.MenuBar.rowHeight)
            .background(
                shape
                    .fill(Color(espalier: Palette.hover))
                    .opacity(isHovered ? 1 : 0)
                    .hoverMotion(isHovered)
            )
            .contentShape(shape)
        }
        .buttonStyle(.bare(.rounded(Metrics.MenuBar.rowRadius)))
        .onHover { isHovered = $0 }
    }
}

extension Metrics {
    /// The menu bar item's card.
    enum MenuBar {
        static let width: CGFloat = 380
        /// Around the rows, and between them and a divider.
        static let inset: CGFloat = 8
        static let rowPadding: CGFloat = 10
        static let rowHeight: CGFloat = 32
        /// Concentric with the card.
        static let rowRadius = Metrics.Radius.sheet - inset
    }
}
