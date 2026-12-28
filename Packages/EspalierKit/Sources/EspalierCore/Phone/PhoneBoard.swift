// The board the iPhone shows, made from the Mac's: the same work in the same
// order, each piece saying what its card says.

import EspalierLink
import EspalierSupport
import Foundation
import GitKit

/// How many characters of a detached HEAD's commit its pill shows.
private let shortSHALength = 7
/// How many of a card's files it names.
private let recentFileLimit = 3

extension Board {
    /// - Parameter details: The details loaded so far, for the cards' totals
    ///   and files.
    @MainActor
    init(_ board: WorkBoard, asOf: Date, details: [WorkID: WorkDetail], presentation: any PhonePresentation) {
        self.init(
            asOf: asOf,
            work: (board.needsYou + board.inProgress).compactMap { piece in
                let id = phoneWorkID(piece.id)
                return WorkCard(piece, id: id, detail: details[id], presentation: presentation)
            },
            quietRepositoryCount: board.quietRepositories.count { !board.checkingRepositories.contains($0.id) },
            isStatusOff: board.isStatusOff,
            checkingCount: board.checkingRepositories.count
        )
    }

    /// The same, made at another time.
    func made(at date: Date) -> Board {
        var board = self
        board.asOf = date
        return board
    }
}

extension WorkDetail {
    func made(at date: Date) -> WorkDetail {
        var detail = self
        detail.asOf = date
        return detail
    }
}

extension WorkCard {
    /// Nil for a piece of work that's quiet.
    @MainActor
    init?(_ piece: PieceOfWork, id: WorkID, detail: WorkDetail?, presentation: any PhonePresentation) {
        guard let state = WorkState(piece) else {
            return nil
        }
        var recentFiles: [RecentFile] = []
        if piece.changedFilesCount > 0 {
            if let detail {
                recentFiles = detail.files
                    .filter(\.isUncommitted)
                    .sorted { ($0.changedAt ?? .distantPast) > ($1.changedAt ?? .distantPast) }
                    .prefix(recentFileLimit)
                    .map { RecentFile(name: $0.name, status: $0.status, changedAt: $0.changedAt) }
            } else {
                recentFiles = piece.changedFilesSample.map {
                    RecentFile(name: POSIXPath.basename($0.path), status: FileStatus($0.kind), changedAt: nil)
                }
            }
        }
        self.init(
            id: id,
            title: piece.title,
            owner: piece.needsDisambiguation ? presentation.owner(of: piece.record) : nil,
            head: WorkHead(piece.head, presentation: presentation),
            state: state,
            changes: detail.flatMap { $0.baseName == nil ? nil : $0.counts },
            uncommittedFileCount: piece.changedFilesCount,
            recentFiles: recentFiles,
            commitSubjects: piece.unpushedCommitSubjects,
            lastChanged: piece.lastChanged,
            lastActivity: piece.latestActivity
        )
    }
}

extension WorkHead {
    @MainActor
    init?(_ head: RepositoryIndicator.Head?, presentation: any PhonePresentation) {
        switch head {
        case .branch(let name)?, .unborn(let name)?:
            self.init(name: name, tone: presentation.tone(ofBranch: name))
        case .detached(let sha)?:
            // A detached HEAD's pill is gray: the tone isn't used.
            self.init(name: String(sha.prefix(shortSHALength)), isDetached: true, tone: .blue)
        case nil:
            return nil
        }
    }
}

extension WorkState {
    /// The piece of work's phase, or its headline when it needs the user;
    /// nil when it's quiet.
    init?(_ piece: PieceOfWork) {
        switch piece.phase {
        case .quiet:
            return nil
        case .inProgress(.changingNow):
            self = .changingNow
        case .inProgress(.waitingOnChecks(let number)):
            self = .waitingOnChecks(pullRequest: number)
        case .needsYou:
            switch piece.headline {
            case .operationStopped(let operation, let conflictedFiles)?:
                self = .operationStopped(StoppedOperation(operation), conflictedFiles: conflictedFiles)
            case .checksFailing(let pullRequest)?:
                self = .checksFailing(pullRequest: pullRequest.number)
            case .changesRequested(let pullRequest)?:
                self = .changesRequested(pullRequest: pullRequest.number)
            case .filesChanged?:
                self = .filesChanged
            case .commitsToPush(let count)?:
                self = .commitsToPush(count)
            case .merged(let pullRequest)?:
                self = .merged(pullRequest: pullRequest.number, base: pullRequest.baseBranch)
            case .commitsToPull(let count)?:
                self = .commitsToPull(count)
            case .pushedWithoutPullRequest?:
                self = .pushedWithoutPullRequest
            case nil:
                return nil
            }
        }
    }
}

extension StoppedOperation {
    init(_ operation: RepositoryIndicator.StoppedOperation) {
        self = switch operation {
        case .rebase: .rebase
        case .merge: .merge
        case .cherryPick: .cherryPick
        case .revert: .revert
        }
    }
}
