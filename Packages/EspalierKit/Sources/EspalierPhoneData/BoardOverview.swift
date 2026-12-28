// What Home says of a board: its sections in order, its title, and the line
// under it. The widgets say the same.

import EspalierLink
import Foundation

/// A board, sorted into Home's sections.
public struct BoardOverview: Sendable, Equatable {
    public struct Section: Sendable, Equatable, Identifiable {
        public enum Kind: Sendable, Hashable {
            case changing, needsYou, waiting
        }

        public var kind: Kind
        public var work: [WorkCard]

        public var id: Kind { kind }
    }

    /// The work changing now, or that was when the Mac left.
    public let changing: [WorkCard]
    public let needsYou: [WorkCard]
    /// The work whose pull request's checks are running.
    public let waiting: [WorkCard]
    /// Whether the Mac isn't there, so nothing is happening now.
    public let isAway: Bool
    public let quietRepositoryCount: Int
    /// How many pieces of work changed since the user last opened them here.
    public let unseenCount: Int

    public init(_ board: Board, isAway: Bool, unseenCount: Int) {
        changing = board.work.filter { $0.state == .changingNow }
        needsYou = board.work.filter(\.state.needsUser)
        waiting = board.work.filter {
            if case .waitingOnChecks = $0.state { true } else { false }
        }
        self.isAway = isAway
        quietRepositoryCount = board.quietRepositoryCount
        self.unseenCount = unseenCount
    }

    /// The sections with work in them. What's changing leads while it is;
    /// once the Mac is away, what needs the user does.
    public var sections: [Section] {
        let changing = Section(kind: .changing, work: changing)
        let needsYou = Section(kind: .needsYou, work: needsYou)
        let waiting = Section(kind: .waiting, work: waiting)
        return (isAway ? [needsYou, changing, waiting] : [changing, needsYou, waiting]).filter { !$0.work.isEmpty }
    }

    /// The most pressing thing, counted.
    public var title: String {
        if isAway {
            if !needsYou.isEmpty {
                needsYouTitle
            } else if !changing.isEmpty {
                wereChanging
            } else {
                restingTitle
            }
        } else if !changing.isEmpty {
            "\(changing.count) changing now"
        } else if !needsYou.isEmpty {
            needsYouTitle
        } else {
            restingTitle
        }
    }

    /// What else there is.
    public var subtitle: String {
        if !isAway, !changing.isEmpty, !needsYou.isEmpty {
            return needsYou.count == 1 ? "1 more needs you" : "\(needsYou.count) more need you"
        }
        if unseenCount > 0 {
            return "\(unseenCount) changed since you last looked"
        }
        if !waiting.isEmpty, !(changing.isEmpty && needsYou.isEmpty) {
            return "\(waiting.count) waiting on checks"
        }
        if needsYou.isEmpty {
            return changing.isEmpty && waiting.isEmpty ? "Everything is clean and in sync" : "Nothing needs you"
        }
        guard isAway else {
            return "Nothing is changing"
        }
        return changing.isEmpty ? "Nothing was changing" : wereChanging
    }

    private var wereChanging: String {
        changing.count == 1 ? "1 was changing" : "\(changing.count) were changing"
    }

    private var needsYouTitle: String {
        needsYou.count == 1 ? "1 needs you" : "\(needsYou.count) need you"
    }

    private var restingTitle: String {
        waiting.isEmpty ? "All quiet" : "\(waiting.count) waiting on checks"
    }
}
