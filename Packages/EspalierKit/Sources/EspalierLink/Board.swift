// What the iPhone shows of the Mac's repositories: Home's pieces of work,
// as the Mac last knew them. The Mac makes these from its own models; the
// iPhone only reads them.

import Foundation

/// A piece of work's identifier: the Mac makes it, and only the Mac reads
/// anything into it. It's ASCII, so it compares as git's bytes do.
public struct WorkID: Hashable, Sendable, Codable, RawRepresentable {
    public let rawValue: String

    public init(rawValue: String) {
        self.rawValue = rawValue
    }

    public init(from decoder: any Decoder) throws {
        rawValue = try decoder.singleValueContainer().decode(String.self)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

/// Everything Home shows.
public struct Board: Sendable, Equatable, Codable {
    /// When the Mac made it.
    public var asOf: Date
    /// The pieces of work that aren't quiet, in the Mac's order: those that
    /// need the user, then those in progress.
    public var work: [WorkCard]
    /// How many repositories are clean and in sync.
    public var quietRepositoryCount: Int
    /// Whether the Mac keeps no repository's status (its setting is off),
    /// so there's nothing to show.
    public var isStatusOff: Bool
    /// The repositories whose status the Mac hasn't loaded yet.
    public var checkingCount: Int

    public init(asOf: Date, work: [WorkCard], quietRepositoryCount: Int, isStatusOff: Bool = false, checkingCount: Int = 0) {
        self.asOf = asOf
        self.work = work
        self.quietRepositoryCount = quietRepositoryCount
        self.isStatusOff = isStatusOff
        self.checkingCount = checkingCount
    }
}

/// A piece of work: one worktree of a repository.
public struct WorkCard: Sendable, Equatable, Codable, Identifiable {
    public var id: WorkID
    /// The repository's name.
    public var title: String
    /// Its owner, when another repository has the same name.
    public var owner: String?
    public var head: WorkHead?
    public var state: WorkState
    /// Everything the branch changes from its base, its commits and
    /// uncommitted changes; nil until the Mac has counted it, or without a
    /// base.
    public var changes: ChangeCounts?
    /// How many files have uncommitted changes.
    public var uncommittedFileCount: Int
    /// A few of the changed files, the latest changed first.
    public var recentFiles: [RecentFile]
    /// The subjects of a few of the commits to push, the newest first.
    public var commitSubjects: [String]
    /// When its files last changed on disk.
    public var lastChanged: Date?
    /// When it last had activity of any kind.
    public var lastActivity: Date?

    public init(
        id: WorkID,
        title: String,
        owner: String? = nil,
        head: WorkHead?,
        state: WorkState,
        changes: ChangeCounts? = nil,
        uncommittedFileCount: Int = 0,
        recentFiles: [RecentFile] = [],
        commitSubjects: [String] = [],
        lastChanged: Date? = nil,
        lastActivity: Date? = nil
    ) {
        self.id = id
        self.title = title
        self.owner = owner
        self.head = head
        self.state = state
        self.changes = changes
        self.uncommittedFileCount = uncommittedFileCount
        self.recentFiles = recentFiles
        self.commitSubjects = commitSubjects
        self.lastChanged = lastChanged
        self.lastActivity = lastActivity
    }
}

/// Where a worktree's HEAD is.
public struct WorkHead: Sendable, Equatable, Codable {
    /// The branch's name, or a detached HEAD's short SHA.
    public var name: String
    public var isDetached: Bool
    /// The color the Mac draws the branch's pill in.
    public var tone: BranchTone

    public init(name: String, isDetached: Bool = false, tone: BranchTone) {
        self.name = name
        self.isDetached = isDetached
        self.tone = tone
    }
}

/// A branch's color.
public enum BranchTone: String, Sendable, Codable, CaseIterable {
    case orange, pink, violet, blue, green, cyan
}

/// Files changed, and lines added and deleted.
public struct ChangeCounts: Sendable, Equatable, Codable {
    public var files: Int
    public var additions: Int
    public var deletions: Int

    public init(files: Int, additions: Int, deletions: Int) {
        self.files = files
        self.additions = additions
        self.deletions = deletions
    }
}

/// A changed file a card names.
public struct RecentFile: Sendable, Equatable, Codable {
    /// The file's name, without its folder.
    public var name: String
    public var status: FileStatus
    /// When it was last written; nil for a deleted file.
    public var changedAt: Date?

    public init(name: String, status: FileStatus, changedAt: Date?) {
        self.name = name
        self.status = status
        self.changedAt = changedAt
    }
}

/// What happened to a file. The raw value is the letter its tile shows.
public enum FileStatus: String, Sendable, Codable, CaseIterable {
    case added = "A"
    case modified = "M"
    case deleted = "D"
    case renamed = "R"
    case copied = "C"
    case conflicted = "U"
}

/// What a piece of work is doing, or why it needs the user: the Mac's phase
/// and headline.
public enum WorkState: Sendable, Equatable, Codable {
    /// Its files changed a moment ago and may again.
    case changingNow
    /// Its pull request, by number, is open and its checks are running.
    case waitingOnChecks(pullRequest: Int)
    /// A rebase, merge, cherry-pick, or revert stopped, with this many files
    /// with conflicts left.
    case operationStopped(StoppedOperation, conflictedFiles: Int)
    case checksFailing(pullRequest: Int)
    case changesRequested(pullRequest: Int)
    case filesChanged
    case commitsToPush(Int)
    case merged(pullRequest: Int, base: String)
    case commitsToPull(Int)
    case pushedWithoutPullRequest

    /// Whether it has something for the user to do.
    public var needsUser: Bool {
        switch self {
        case .changingNow, .waitingOnChecks: false
        default: true
        }
    }
}

/// An operation git stopped in.
public enum StoppedOperation: String, Sendable, Codable {
    case rebase, merge, cherryPick, revert
}
