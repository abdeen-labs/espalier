// Commit Info, the inspector: what the commit's header doesn't show, as
// soft cards or as label and value rows. When it was authored and committed in full (and by whom,
// when the committer isn't the author), its parents (which select them),
// the branches pointing at it (its tags are in the header), its
// co-authors, and its other trailers. The message, the
// author, and the ID are the header's.

import EspalierCore
import EspalierSupport
import GitKit
import SwiftUI

/// What Commit Info shows.
nonisolated struct CommitInfoContent: Sendable, Equatable {
    struct Person: Sendable, Equatable {
        var name: String
        var email: String
    }

    struct Parent: Sendable, Equatable, Identifiable {
        var sha: String
        /// The parent's summary, when it's loaded.
        var summary: String?

        var id: String {
            sha
        }
    }

    struct TrailerLine: Sendable, Equatable, Identifiable {
        var token: String
        var value: String

        var id: String {
            "\(token): \(value)"
        }

        /// Whether the value is a name with an address ("Name <email>"),
        /// as Signed-off-by's is.
        var isAddress: Bool {
            GitAuthor.parse(value) != nil
        }
    }

    var authorEmail: String
    var authoredDate: Date
    /// The committer, when it isn't the author.
    var committer: Person?
    var committedDate: Date
    var parents: [Parent]
    /// The branches pointing at the commit.
    var branches: [RefCapsuleContent]
    /// "Name <email>" of each co-author.
    var coAuthors: [String]
    /// The trailers other than co-authors.
    var trailers: [TrailerLine]
}

extension CommitInfoContent {
    /// Commit Info for `commit` in `repository`'s history.
    @MainActor
    init(_ commit: Commit, repository: RepositoryModel) {
        let history = repository.history
        let track = history.row(of: commit.sha).map { history.graph[$0].track } ?? 0
        let presentation = GraphPresentation(repository: repository, place: .history)
        let isOwnCommit = JSCompat.strictEquals(commit.author.name, commit.committer.name)
            && JSCompat.strictEquals(commit.author.email, commit.committer.email)
        self.init(
            authorEmail: commit.author.email,
            authoredDate: commit.author.date,
            committer: isOwnCommit ? nil : Person(name: commit.committer.name, email: commit.committer.email),
            committedDate: commit.committer.date,
            parents: commit.parentSHAs.map { Parent(sha: $0, summary: history.commit($0).map { RichText.emojified($0.summary) }) },
            branches: presentation.refCapsules(history.refs(at: commit.sha).filter { $0.kind != .tag }, sha: commit.sha, track: track),
            coAuthors: commit.coAuthors.map { "\($0.name) <\($0.email)>" },
            trailers: commit.trailers.filter { !isCoAuthoredByTrailer($0) }.map { TrailerLine(token: $0.token, value: $0.value) }
        )
    }
}

extension Metrics {
    /// Commit Info's cards and rows.
    enum CommitInfo {
        /// Between the cards.
        static let cardSpacing: CGFloat = 10
        /// The rows' labels' column.
        static let labelWidth: CGFloat = 88
    }
}

/// Commit Info for one commit (`HistoryThemeStyle.commitInfo`): a card per
/// kind of fact (dates, parents, branches, co-authors, trailers), each
/// under its heading, or a row per fact, hairlines between. A branch made
/// or deleted at the commit fades in or out of its card or row, what's
/// below moving with it (`CommitInspector` keeps another commit's info
/// from animating).
struct CommitInfoView: View {
    let content: CommitInfoContent
    /// The colors of the branches' tags.
    var palette = TrackPalette.Resolved()
    var selectParent: (String) -> Void = { _ in }
    @Environment(\.dateTimeFormatting) private var formatting
    @Environment(\.timeZone) private var timeZone
    @Environment(\.motion) private var motion

    var body: some View {
        ScrollView(.vertical) {
            Group {
                switch Theme.current.style.history.commitInfo {
                case .card: cards
                case .plain: rows
                }
            }
            .motion(Motion.arrive, value: content.branches)
            .unbouncedScrollContent()
        }
        .scrollBounceBehavior(.basedOnSize)
    }

    // MARK: Rows

    /// A row per fact, hairlines between.
    private var rows: some View {
        VStack(alignment: .leading, spacing: 0) {
            row("Authored") {
                Text(fullDate(content.authoredDate))
                    .textSelection(.enabled)
                if !content.authorEmail.isEmpty {
                    address(content.authorEmail)
                        .foregroundStyle(.text2)
                }
            }
            Hairline()
            row("Committed") {
                Text(fullDate(content.committedDate))
                    .textSelection(.enabled)
                if let committer = content.committer {
                    address("by \(committer.name)")
                        .foregroundStyle(.text2)
                    if !committer.email.isEmpty {
                        address(committer.email)
                            .foregroundStyle(.text2)
                    }
                }
            }
            if !content.parents.isEmpty {
                Hairline()
                row(content.parents.count == 1 ? "Parent" : "Parents") {
                    ForEach(content.parents) { parent in
                        parentLink(parent)
                    }
                }
            }
            if !content.branches.isEmpty {
                Group {
                    Hairline()
                    row(content.branches.count == 1 ? "Branch" : "Branches") {
                        ForEach(content.branches) { ref in
                            RefCapsule(ref, palette: palette)
                                .transition(motion.animates ? .opacity : .identity)
                        }
                    }
                }
                .transition(motion.animates ? .opacity : .identity)
            }
            if !content.coAuthors.isEmpty {
                Hairline()
                row("Co-Authors") {
                    ForEach(content.coAuthors, id: \.self) { coAuthor in
                        person(coAuthor)
                    }
                }
            }
            ForEach(content.trailers) { trailer in
                Hairline()
                row(trailer.token) {
                    if trailer.isAddress {
                        person(trailer.value)
                    } else {
                        Text(trailer.value)
                            .textSelection(.enabled)
                    }
                }
            }
        }
        .padding(.horizontal, Metrics.insetLarge)
        .padding(.vertical, Metrics.grid)
    }

    /// A row: the label in its column, the value beside it.
    private func row<Value: View>(_ label: String, @ViewBuilder value: () -> Value) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Metrics.insetMedium) {
            Text(label)
                .foregroundStyle(.text3)
                .lineLimit(2)
                .frame(width: Metrics.CommitInfo.labelWidth, alignment: .leading)
            VStack(alignment: .leading, spacing: Metrics.grid) {
                value()
            }
            .foregroundStyle(.text)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(Typography.secondary)
        .padding(.vertical, Metrics.insetSmall)
    }

    // MARK: Cards

    /// A card per kind of fact.
    private var cards: some View {
        VStack(alignment: .leading, spacing: Metrics.CommitInfo.cardSpacing) {
            card("Dates") {
                fact("Authored") {
                    Text(fullDate(content.authoredDate))
                        .textSelection(.enabled)
                    if !content.authorEmail.isEmpty {
                        address(content.authorEmail)
                            .foregroundStyle(.text2)
                    }
                }
                fact("Committed") {
                    Text(fullDate(content.committedDate))
                        .textSelection(.enabled)
                    if let committer = content.committer {
                        address(committer.email.isEmpty ? "by \(committer.name)" : "by \(committer.name) <\(committer.email)>")
                            .foregroundStyle(.text2)
                    }
                }
            }
            if !content.parents.isEmpty {
                card(content.parents.count == 1 ? "Parent" : "Parents") {
                    ForEach(content.parents) { parent in
                        parentLink(parent)
                    }
                }
            }
            if !content.branches.isEmpty {
                card(content.branches.count == 1 ? "Branch" : "Branches") {
                    RefPillFlow(spacing: Metrics.Pill.spacing) {
                        ForEach(content.branches) { ref in
                            RefCapsule(ref, palette: palette)
                                .transition(motion.animates ? .opacity : .identity)
                        }
                    }
                }
                .transition(motion.animates ? .opacity : .identity)
            }
            if !content.coAuthors.isEmpty {
                card("Co-Authors") {
                    ForEach(content.coAuthors, id: \.self) { coAuthor in
                        address(coAuthor)
                    }
                }
            }
            if !content.trailers.isEmpty {
                card("Trailers") {
                    ForEach(content.trailers) { trailer in
                        fact(trailer.token) {
                            if trailer.isAddress {
                                address(trailer.value)
                            } else {
                                Text(trailer.value)
                                    .textSelection(.enabled)
                            }
                        }
                    }
                }
            }
        }
        .padding(Metrics.insetMedium)
    }

    /// A card: its heading, then what it says.
    private func card<Content: View>(_ heading: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: Metrics.insetSmall) {
            Text(heading)
                .font(Typography.cardHeading)
                .foregroundStyle(.text3)
                .accessibilityAddTraits(.isHeader)
            content()
        }
        .font(Typography.secondary)
        .foregroundStyle(.text)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Metrics.insetMedium)
        .cardSurface()
        .accessibilityElement(children: .contain)
    }

    /// A fact in a card: its label above its value.
    private func fact<Value: View>(_ label: String, @ViewBuilder value: () -> Value) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .fontWeight(.semibold)
                .foregroundStyle(.text)
                .lineLimit(2)
            VStack(alignment: .leading, spacing: 2) {
                value()
            }
            .foregroundStyle(.text2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// An email address, or a name with one, on one line: its middle cut
    /// when it's too wide, and whole in its tooltip.
    private func address(_ text: String) -> some View {
        Text(verbatim: text)
            .lineLimit(1)
            .truncationMode(.middle)
            .textSelection(.enabled)
            .tooltip(text)
    }

    /// A person in a row's value column, which is too narrow for a name
    /// and an address on one line: "Name <address>" as the name over the
    /// address, anything else as it is.
    @ViewBuilder
    private func person(_ text: String) -> some View {
        if let open = text.lastIndex(of: "<"), text.hasSuffix(">"), open > text.startIndex {
            let name = text[..<open].trimmingCharacters(in: .whitespaces)
            let email = String(text[text.index(after: open)..<text.index(before: text.endIndex)])
            if name.isEmpty || email.isEmpty {
                address(text)
            } else {
                address(name)
                address(email)
                    .foregroundStyle(.text2)
            }
        } else {
            address(text)
        }
    }

    private func parentLink(_ parent: CommitInfoContent.Parent) -> some View {
        Button {
            selectParent(parent.sha)
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: Metrics.insetSmall) {
                Text(shortenSHA(parent.sha))
                    .font(Typography.sha)
                if let summary = parent.summary {
                    Text(summary.isEmpty ? CommitRowContent.emptySummary : summary)
                        .lineLimit(1)
                        .foregroundStyle(.text2)
                }
            }
        }
        .buttonStyle(.textLink)
        .tooltip("Select \(shortenSHA(parent.sha))")
    }

    /// The date in full, as the user's settings format it.
    private func fullDate(_ date: Date) -> String {
        RelativeTime.formatDate(date, formatting: formatting, timeZone: timeZone)
    }
}

/// Commit Info for the selected commit.
public struct CommitInspector: View {
    private let repository: RepositoryModel
    @Environment(WindowContext.self) private var context
    @Environment(\.numberFormat) private var numberFormat

    public init(repository: RepositoryModel) {
        self.repository = repository
    }

    public var body: some View {
        let history = repository.history
        let shas = history.selection.shas
        if history.isWorkingCopySelected {
            PlaceholderNote("Uncommitted changes have no commit info")
        } else if shas.count > 1 {
            PlaceholderNote("\(formatCount(shas.count, numberFormat)) commits selected")
        } else if let sha = shas.first, let commit = history.commit(sha) {
            CommitInfoView(content: CommitInfoContent(commit, repository: repository), palette: .history(of: repository)) { parent in
                Task {
                    await context.state.history.navigator.goToCommit(parent, in: history)
                }
            }
            // Another commit, or the same one after a checkout, shows at
            // once.
            .motionScope(AnyHashable([sha, repository.gitState.tip.branch?.ref ?? ""]))
        } else {
            PlaceholderNote("No commit selected")
        }
    }
}
