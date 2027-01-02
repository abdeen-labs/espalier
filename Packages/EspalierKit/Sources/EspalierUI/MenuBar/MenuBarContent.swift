// What the menu bar item's card shows, as values: Espalier makes them while
// it runs and the menu bar app draws them, or makes its own while Espalier is
// quit.

import EspalierCore
import EspalierLink
import Foundation
import GitKit

/// What the card shows.
nonisolated struct MenuBarContent: Codable, Equatable, Sendable {
    /// The most rows a section shows.
    static let rowLimit = 5

    struct Branch: Codable, Equatable, Sendable {
        /// The branch's name, or the short SHA.
        var name: String
        var isDetached: Bool
    }

    enum Status: Codable, Equatable, Sendable {
        /// Changing now, with its lines once they're counted.
        case changing(WorkLineCounts?)
        case other(WorkMark, title: String)
    }

    /// A piece of work.
    struct Row: Codable, Equatable, Identifiable, Sendable {
        var repositoryID: RepositoryID
        var path: String
        var title: String
        /// The owner (or folder) when another repository has the same title.
        var owner: String?
        var branch: Branch?
        var status: Status

        var id: WorktreeKey {
            WorktreeKey(repositoryID: repositoryID, path: path)
        }
    }

    struct Section: Codable, Equatable, Sendable {
        /// The first `rowLimit` rows.
        var rows: [Row] = []
        /// How many more there are.
        var more = 0

        init() {}

        init(_ rows: [Row]) {
            self.rows = Array(rows.prefix(MenuBarContent.rowLimit))
            more = rows.count - self.rows.count
        }
    }

    /// A paired iPhone.
    struct Phone: Codable, Equatable, Identifiable, Sendable {
        var id: String
        var name: String
        var status: String
    }

    var inProgress = Section()
    var needsYou = Section()
    var phones: [Phone] = []
    var isStatusOff = false
    var isChecking = false

    /// While nothing is known yet.
    static let checking: MenuBarContent = {
        var content = MenuBarContent()
        content.isChecking = true
        return content
    }()
}

extension MenuBarContent {
    init(_ home: HomeContent, counts: [WorktreeKey: WorkLineCounts] = [:], phones: [PairedPhone] = [], numberFormat: NumberFormat) {
        inProgress = Section(home.inProgress.map { row in
            let status: Status = if case .changingNow = row.phase {
                .changing(counts[row.id])
            } else {
                .other(row.phase.mark, title: row.phase.title)
            }
            return Row(row.id, title: row.title, owner: row.owner, branch: row.branch, status: status)
        })
        needsYou = Section(home.cards.map { card in
            Row(card.id, title: card.title, owner: card.owner, branch: card.branch, status: .other(card.headline.mark, title: card.headline.title(numberFormat)))
        })
        self.phones = phones.map { phone in
            let status = switch phone.status {
            case .connected: "Connected"
            case .away: "Not connected"
            case .macOffline: "Offline"
            }
            return Phone(id: phone.id.description, name: phone.name, status: status)
        }
        isStatusOff = home.isStatusOff
        isChecking = home.checkingCount > 0
    }

    /// The rows changing now, whose lines are counted.
    var changing: [WorktreeKey] {
        inProgress.rows.compactMap { row in
            if case .changing = row.status { row.id } else { nil }
        }
    }
}

private extension MenuBarContent.Row {
    init(_ key: WorktreeKey, title: String, owner: String?, branch: HomeBranchLabel?, status: MenuBarContent.Status) {
        self.init(
            repositoryID: key.repositoryID,
            path: key.path,
            title: title,
            owner: owner,
            branch: branch.map { MenuBarContent.Branch(name: $0.text, isDetached: $0.isDetached) },
            status: status
        )
    }
}

/// Makes the card's content of an app model and keeps it current. While the
/// card is open, it counts the lines of the work changing now.
@MainActor
final class MenuBarSource {
    /// What the counts are loaded again for: the work changing, and when
    /// each last changed.
    private struct Load: Equatable {
        var keys: [WorktreeKey]
        var times: [Date?]
    }

    private let app: AppModel
    private let publish: (MenuBarContent) -> Void
    private var counts: [WorktreeKey: WorkLineCounts] = [:]
    private var published: MenuBarContent?
    private var load: Load?
    private var loading: Task<Void, Never>?
    private var isStopped = false

    var isCardOpen = false {
        didSet {
            if isCardOpen != oldValue {
                stopCounting()
                countLines()
            }
        }
    }

    /// Publishes the content now, and again each time it changes.
    init(app: AppModel, publish: @escaping (MenuBarContent) -> Void) {
        self.app = app
        self.publish = publish
        follow()
    }

    func stop() {
        isStopped = true
        stopCounting()
    }

    private func follow() {
        guard !isStopped else {
            return
        }
        withObservationTracking {
            update()
        } onChange: { [weak self] in
            Task { @MainActor in
                self?.follow()
            }
        }
        countLines()
    }

    private func update() {
        guard app.loadState == .ready else {
            return
        }
        // Colors are the menu bar app's to choose: it has the look.
        let home = HomeContent.make(board: app.board, branchColor: { _, _ in Palette.text3 })
        let content = MenuBarContent(home, counts: counts, phones: app.phone.phones, numberFormat: app.preferences.numberFormat)
        if content != published {
            published = content
            publish(content)
        }
    }

    private func countLines() {
        guard isCardOpen, !isStopped, let keys = published?.changing else {
            return
        }
        let pieces = app.board.inProgress.filter { keys.contains($0.id) }
        let load = Load(keys: keys, times: pieces.map(\.lastChanged))
        guard load != self.load else {
            return
        }
        self.load = load
        loading?.cancel()
        loading = Task { [weak self, app] in
            for piece in pieces {
                let counted = await app.loadLineCounts(of: piece)
                guard !Task.isCancelled, let self else {
                    return
                }
                self.counts[piece.id] = counted
                self.update()
            }
        }
    }

    private func stopCounting() {
        loading?.cancel()
        loading = nil
        load = nil
    }
}
