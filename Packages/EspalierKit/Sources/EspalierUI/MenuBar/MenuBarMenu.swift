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

/// The card, following the item's content.
struct MenuBarMenu: View {
    let item: MenuBarItem
    let perform: (MenuBarAction) -> Void

    var body: some View {
        MenuBarCard(content: item.content, perform: perform)
            .environment(\.numberFormat, Preferences(store: PreferenceStore(.standard)).numberFormat)
    }
}

/// The card's drawing.
struct MenuBarCard: View {
    let content: MenuBarContent
    var perform: (MenuBarAction) -> Void = { _ in }
    @Environment(\.numberFormat) private var numberFormat

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if content.inProgress.rows.isEmpty, content.needsYou.rows.isEmpty {
                Text(emptyMessage)
                    .font(Typography.row)
                    .foregroundStyle(.text2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, Metrics.MenuBar.rowPadding)
                    .padding(.vertical, Metrics.insetSmall)
            }
            section("In Progress", content.inProgress)
            section("Needs You", content.needsYou)
            divider
            ForEach(content.phones) { phone in
                HStack(spacing: Metrics.insetSmall) {
                    Image(systemName: "iphone")
                        .frame(width: Metrics.symbolWidth)
                        .accessibilityHidden(true)
                    Text(phone.name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: Metrics.insetSmall)
                    Text(phone.status)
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
            if !content.phones.isEmpty {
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
    private func section(_ title: String, _ section: MenuBarContent.Section) -> some View {
        if !section.rows.isEmpty {
            SectionLabel(title)
                .padding(.horizontal, Metrics.MenuBar.rowPadding)
                .padding(.top, Metrics.insetSmall)
                .padding(.bottom, Metrics.grid)
            ForEach(section.rows) { workRow($0) }
            if section.more > 0 {
                MenuBarRow {
                    perform(.showHome)
                } label: {
                    Text("\(formatCount(section.more, numberFormat)) more")
                        .font(Typography.row)
                        .foregroundStyle(.text2)
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private func workRow(_ row: MenuBarContent.Row) -> some View {
        MenuBarRow {
            perform(.open(row.id))
        } label: {
            HomeRepositoryTitle(title: row.title, owner: row.owner, font: Typography.row.weight(.bold))
            if let branch = row.branch {
                HomeBranchView(branch: label(branch), size: .small)
            }
            Spacer(minLength: Metrics.grid)
            Group {
                switch row.status {
                case .changing(let counts):
                    if let counts {
                        LineCountPills(added: counts.added, deleted: counts.deleted)
                    }
                case .other(let mark, let title):
                    status(mark, title)
                }
            }
            .fixedSize()
            .layoutPriority(1)
        }
    }

    private func label(_ branch: MenuBarContent.Branch) -> HomeBranchLabel {
        HomeBranchLabel(
            text: branch.name,
            isDetached: branch.isDetached,
            color: branch.isDetached ? Palette.text3 : TrackPalette.color(forBranch: branch.name, isCurrent: false, isDefault: false)
        )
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
