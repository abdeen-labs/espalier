// The lines a piece of work adds and removes, for the menu bar's list: the
// same count the iPhone shows (`loadWork`).

import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import os

private let logger = Log.logger(category: "work")

/// The lines a piece of work adds and removes.
public struct WorkLineCounts: Sendable, Equatable, Codable {
    public var added: Int
    public var deleted: Int

    public init(added: Int, deleted: Int) {
        self.added = added
        self.deleted = deleted
    }
}

extension AppModel {
    /// Counts the lines `piece` adds and removes since its base, or in its
    /// uncommitted changes without one. Nil when git can't tell.
    public func loadLineCounts(of piece: PieceOfWork) async -> WorkLineCounts? {
        let request = PhoneWorkRequest(
            path: piece.path,
            record: piece.record,
            remoteNames: models[piece.record.id]?.gitState.remotes.all.map(\.name) ?? []
        )
        do {
            guard let work = try await environment.withRuntimes({ try await loadWork(request) }) else {
                return nil
            }
            return WorkLineCounts(
                added: work.files.reduce(0) { $0 + ($1.summary.additions ?? 0) },
                deleted: work.files.reduce(0) { $0 + ($1.summary.deletions ?? 0) }
            )
        } catch {
            if !Task.isCancelled {
                logger.error("Could not count a worktree's lines: \(error.localizedDescription, privacy: .public)")
            }
            return nil
        }
    }
}
