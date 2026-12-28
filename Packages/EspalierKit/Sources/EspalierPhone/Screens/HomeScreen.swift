// Home: what's changing on the Mac, and what needs the user.

#if os(iOS)
import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import SwiftUI

struct HomeScreen: View {
    let model: PhoneModel
    let link: LinkModel
    @Environment(\.theme) private var theme

    var body: some View {
        // The times on it move on.
        TimelineView(.periodic(from: .now, by: 20)) { _ in
            let now = model.now()
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    HomeHeader(link: link) { model.path.append(.settings) }
                    content(now: now)
                        .padding(.horizontal, 14)
                }
                .padding(.top, 6)
                .padding(.bottom, 28)
                .motion(Motion.arrive, value: link.board)
                .motion(Motion.arrive, value: link.status)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .overlay(alignment: .top) {
            // What scrolls under the clock fades out.
            Rectangle()
                .fill(theme.backdrop)
                .mask(LinearGradient(stops: [.init(color: .black, location: 0.7), .init(color: .clear, location: 1)], startPoint: .top, endPoint: .bottom))
                .frame(height: 0)
                .background(theme.backdrop, ignoresSafeAreaEdges: .top)
                .allowsHitTesting(false)
        }
        .background(theme.backdrop, ignoresSafeAreaEdges: .all)
    }

    @ViewBuilder
    private func content(now: Date) -> some View {
        StatusBanner(link: link, now: now)
        if let board = link.board, let overview = link.overview {
            if board.isStatusOff {
                message(
                    "Status Tracking Is Off", "Turn on repository status in Espalier Settings on \(link.pairing.peerName) to view changes here.",
                    "eye.slash", theme.violet, .fan
                )
            } else if overview.sections.isEmpty {
                if board.checkingCount > 0 {
                    message("Checking Repositories", "Scanning \(counted(board.checkingCount, "repository", "repositories")) on \(link.pairing.peerName).", "magnifyingglass", theme.blue, .drop)
                } else {
                    message(
                        "All Quiet",
                        board.quietRepositoryCount == 0
                            ? "Repositories added to Espalier on \(link.pairing.peerName) will appear here when they have active changes."
                            : "All repositories on \(link.pairing.peerName) are clean and up to date.",
                        "checkmark", theme.added, .rise
                    )
                }
            } else {
                let expanded = link.isAway ? nil : overview.sections.first?.work.first?.id
                ForEach(overview.sections) { section in
                    SectionHeader(title: title(section.kind, isAway: overview.isAway), count: section.work.count)
                    ForEach(section.work) { card in
                        Button {
                            model.path.append(.work(card.id))
                        } label: {
                            WorkCardView(card: card, isAway: link.isAway, isUnseen: link.isUnseen(card), isExpanded: card.id == expanded, now: now)
                        }
                        .buttonStyle(CardButtonStyle())
                        .padding(.bottom, 10)
                    }
                }
                footer(board)
            }
        } else if link.isLoaded {
            message("Waiting for \(link.pairing.peerName)", "Your repositories will appear here once your Mac syncs.", "laptopcomputer", theme.blue, .drop)
        }
    }

    private func title(_ section: BoardOverview.Section.Kind, isAway: Bool) -> String {
        switch section {
        case .changing: isAway ? "Was Changing" : "Changing Now"
        case .needsYou: "Needs You"
        case .waiting: "Waiting on Checks"
        }
    }

    private func message(_ title: String, _ message: String, _ systemImage: String, _ tint: ThemeColor, _ tiles: CenteredMessage<EmptyView>.Tiles) -> some View {
        CenteredMessage(title: title, message: message, systemImage: systemImage, tint: tint, tiles: tiles)
            .padding(.top, 72)
    }

    @ViewBuilder
    private func footer(_ board: Board) -> some View {
        let lines = [
            board.checkingCount > 0 ? "Checking \(counted(board.checkingCount, "more repository", "more repositories"))" : nil,
            board.quietRepositoryCount > 0 ? "\(counted(board.quietRepositoryCount, "other repository", "other repositories")) clean and up to date" : nil,
        ].compactMap(\.self)
        if !lines.isEmpty {
            Text(lines.joined(separator: "\n"))
                .font(PhoneFonts.text(14, relativeTo: .footnote))
                .foregroundStyle(theme.text2)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
                .padding(.top, 14)
        }
    }
}

/// The Mac and how it is, Home's title, and the way to Settings.
private struct HomeHeader: View {
    let link: LinkModel
    let openSettings: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                MacStatusLine(link: link)
                    .frame(minHeight: 44)
                Spacer(minLength: 8)
                RoundButton("Settings", systemImage: "gearshape", action: openSettings)
            }
            if let overview = link.overview, !overview.sections.isEmpty, link.board?.isStatusOff == false {
                Text(overview.title)
                    .font(PhoneFonts.text(33, .heavy, relativeTo: .largeTitle))
                    .tracking(-0.5)
                    .foregroundStyle(theme.text)
                    .contentTransition(.numericText())
                    .accessibilityAddTraits(.isHeader)
                    .padding(.top, 5)
                Text(overview.subtitle)
                    .font(PhoneFonts.text(16))
                    .foregroundStyle(theme.text2)
                    .contentTransition(.numericText())
                    .padding(.top, 1)
            }
        }
        .padding(.leading, 22)
        .padding(.trailing, 20)
    }
}

/// "MacBook Pro ● Live".
struct MacStatusLine: View {
    let link: LinkModel
    @Environment(\.theme) private var theme

    var body: some View {
        let state = state
        HStack(spacing: 7) {
            Image(systemName: "laptopcomputer")
                .font(.system(size: 14, weight: .semibold))
                .accessibilityHidden(true)
            Text(link.pairing.peerName)
                .lineLimit(1)
            Circle()
                .fill(state.color)
                .frame(width: 7, height: 7)
                .padding(.leading, 2)
            Text(state.title)
                .foregroundStyle(state.color)
                .lineLimit(1)
                .layoutPriority(1)
                .contentTransition(.opacity)
        }
        .font(PhoneFonts.text(14.5, .semibold, relativeTo: .subheadline))
        .foregroundStyle(theme.text2)
        .accessibilityElement(children: .combine)
    }

    private var state: (title: String, color: ThemeColor) {
        switch link.status {
        case .live: ("Live", theme.added)
        case .connecting: ("Connecting", theme.text2)
        case .away(let absence):
            switch absence.reason {
            case .asleep: ("Asleep", theme.text2)
            case .quit: ("Quit", theme.text2)
            case nil: ("Away", theme.text2)
            }
        case .offline: ("Offline", theme.text2)
        case .unreachable: ("Can't connect", theme.modified)
        }
    }
}

/// Why what's shown isn't of now.
struct StatusBanner: View {
    let link: LinkModel
    let now: Date
    @Environment(\.theme) private var theme

    var body: some View {
        if let content {
            SoftBanner(title: content.title, message: content.message, systemImage: content.systemImage, tint: content.tint) {
                if link.status == .unreachable {
                    Button("Try Again") { link.retry() }
                        .buttonStyle(.quietCapsule)
                }
            }
            .padding(.top, 16)
            .transition(.opacity)
        }
    }

    private var content: (title: String, message: String, systemImage: String, tint: ThemeColor)? {
        let was = link.board == nil ? "" : "Showing the last snapshot. "
        switch link.status {
        case .live, .connecting:
            return nil
        case .away(let absence):
            let time = absence.since.map { " " + RelativeWording.when($0, now: now) } ?? ""
            return switch absence.reason {
            case .asleep: ("Your Mac went to sleep\(time)", was + "Updates will resume when your Mac wakes.", "moon.zzz.fill", theme.violet)
            case .quit: ("Espalier closed on your Mac\(time)", was + "Updates will resume when Espalier opens.", "power", theme.orange)
            case nil: ("Your Mac went offline\(time)", was + "Updates will resume when your Mac reconnects.", "wifi.slash", theme.orange)
            }
        case .offline:
            let time = link.board.map { " from " + RelativeWording.at($0.asOf, now: now) } ?? ""
            return ("No Internet Connection", time.isEmpty ? "Will connect when your iPhone is back online." : "Showing snapshot\(time). Updates will resume when back online.", "wifi.slash", theme.orange)
        case .unreachable:
            return ("Can't Reach Relay Server", "Your iPhone is online, but the relay server isn't responding.", "exclamationmark.icloud", theme.modified)
        }
    }
}

/// "Changing Now 3".
struct SectionHeader: View {
    let title: String
    let count: Int
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            Text(title)
                .font(PhoneFonts.text(15, .bold, relativeTo: .subheadline))
            Text(count.formatted())
                .codeFont(13.5, weight: 500, relativeTo: .subheadline)
                .contentTransition(.numericText())
        }
        .foregroundStyle(theme.text2)
        .padding(EdgeInsets(top: 20, leading: 6, bottom: 9, trailing: 6))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// A piece of work on Home.
struct WorkCardView: View {
    let card: WorkCard
    let isAway: Bool
    let isUnseen: Bool
    let isExpanded: Bool
    let now: Date
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 9) {
                let stack = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 5)) : AnyLayout(HStackLayout(spacing: 9))
                stack {
                    Text(name)
                        .font(PhoneFonts.text(18.5, .bold, relativeTo: .headline))
                        .tracking(-0.1)
                        .foregroundStyle(theme.text)
                        .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                        .layoutPriority(1)
                    if let head = card.head {
                        BranchPill(head)
                    }
                }
                Spacer(minLength: 0)
                if isUnseen {
                    Circle()
                        .fill(theme.accent)
                        .frame(width: 9, height: 9)
                        .accessibilityLabel("Updated since last viewed")
                        .transition(.scale.combined(with: .opacity))
                }
            }
            headline
            if isExpanded {
                WorkCardDetails(card: card, now: now)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 17)
        .padding(.vertical, 15)
        .card()
        .accessibilityElement(children: .combine)
    }

    private var name: String {
        card.owner.map { "\($0)/\(card.title)" } ?? card.title
    }

    private var headline: some View {
        let isTall = typeSize.isAccessibilitySize
        let stack = isTall ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 9))
        return stack {
            HStack(spacing: 9) {
                Image(systemName: card.symbol(isAway: isAway))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(theme.mark(card.markTone(isAway: isAway)))
                    .frame(width: 21)
                    .accessibilityHidden(true)
                Text(card.headline)
                    .font(PhoneFonts.text(16, .semibold))
                    .foregroundStyle(theme.text)
                    .lineLimit(isTall ? 3 : 1)
                    .contentTransition(.numericText())
                if !isTall {
                    detail
                }
            }
            if isTall {
                detail
            } else {
                Spacer(minLength: 0)
            }
            if card.isAboutFiles, let changes = card.changes {
                CountPills(changes)
            }
        }
    }

    @ViewBuilder
    private var detail: some View {
        if let text = card.detail ?? time {
            Text(text)
                .font(PhoneFonts.text(15))
                .foregroundStyle(theme.text2)
                .lineLimit(1)
        }
    }

    private var time: String? {
        guard card.isAboutFiles, let changed = card.lastChanged else {
            return nil
        }
        return isAway ? RelativeWording.when(changed, now: now) : RelativeWording.ago(changed, now: now)
    }
}

/// The first card's files, the latest changed first, or its commits.
private struct WorkCardDetails: View {
    let card: WorkCard
    let now: Date
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            if !card.recentFiles.isEmpty {
                ForEach(Array(card.recentFiles.prefix(3).enumerated()), id: \.offset) { _, file in
                    row {
                        StatusTile(file.status)
                    } trailing: {
                        if !typeSize.isAccessibilitySize, let changed = file.changedAt {
                            Text(RelativeWording.ago(changed, now: now))
                                .font(PhoneFonts.text(14, relativeTo: .footnote))
                                .foregroundStyle(theme.text3)
                                .lineLimit(1)
                                .layoutPriority(1)
                        }
                    } text: {
                        Text(file.name)
                    }
                }
            } else {
                ForEach(Array(card.commitSubjects.prefix(3).enumerated()), id: \.offset) { _, subject in
                    row {
                        Circle()
                            .strokeBorder(theme.line2, lineWidth: 2)
                            .frame(width: 11, height: 11)
                            .frame(width: 21)
                    } trailing: {
                        EmptyView()
                    } text: {
                        Text(subject)
                    }
                }
            }
        }
        .padding(.top, 3)
    }

    private func row(@ViewBuilder mark: () -> some View, @ViewBuilder trailing: () -> some View, @ViewBuilder text: () -> some View) -> some View {
        HStack(spacing: 10) {
            mark()
            text()
                .font(PhoneFonts.text(15.5))
                .foregroundStyle(theme.text)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 0)
            trailing()
        }
    }
}
#endif
