// What the Mac and the iPhone say to each other, inside the encryption.

import Foundation

/// A question from the iPhone, answered by the `LinkReply` with its ID.
public struct LinkRequestID: Hashable, Sendable, Codable {
    public let rawValue: UUID

    public init(rawValue: UUID = UUID()) {
        self.rawValue = rawValue
    }
}

/// What the iPhone sends.
public enum PhoneMessage: Sendable, Equatable, Codable {
    /// The app is open: the Mac sends the board now, and again as it
    /// changes, while the iPhone is connected.
    case appeared
    /// The piece of work on screen, whose detail the Mac sends again as it
    /// changes; nil once none is.
    case focused(WorkID?)
    case request(LinkRequestID, PhoneRequest)
    /// Marks a file viewed, or not, with the content the iPhone showed. The
    /// Mac leaves the mark alone when the file has changed since.
    case setViewed(work: WorkID, file: FileID, contentID: String, viewed: Bool)
    /// The user unpaired on the iPhone.
    case unpaired
}

/// What the iPhone can ask for. Every one only reads.
public enum PhoneRequest: Sendable, Equatable, Codable {
    case work(WorkID)
    /// A file's diff from the base to the working tree.
    case diff(WorkID, FileID)
    /// The files a commit changes.
    case commit(WorkID, sha: String)
    /// A file's diff in a commit.
    case commitDiff(WorkID, sha: String, FileID)
}

/// What the Mac sends.
public enum MacMessage: Sendable, Equatable, Codable {
    case board(Board)
    /// The piece of work the iPhone shows, changed.
    case work(WorkDetail)
    case reply(LinkRequestID, LinkReply)
    /// The Mac is going to sleep, or Espalier is quitting.
    case leaving(MacAbsence)
    /// The user removed this iPhone on the Mac.
    case unpaired
}

/// Why the Mac left.
public enum MacAbsence: String, Sendable, Codable {
    case asleep, quit
}

/// The answer to a `PhoneRequest`.
public enum LinkReply: Sendable, Equatable, Codable {
    case work(WorkDetail)
    case diff(FileDiff)
    /// A commit's files; their marks are always `notViewed`.
    case commit(CommitSummary, files: [WorkFile])
    case failed(LinkFailure)
}

/// Why the Mac couldn't answer.
public enum LinkFailure: String, Sendable, Equatable, Codable, Error {
    /// The worktree, commit, or file is gone.
    case notFound
    /// Git failed.
    case failed
}

/// What the relay keeps for an iPhone that connects while the Mac is away:
/// the board, and as much of the work in it as fits.
public struct LinkSnapshot: Sendable, Equatable, Codable {
    public var board: Board
    /// The details of the work on the board, most worth reading first.
    public var details: [WorkDetail]
    /// Diffs of those details' files.
    public var diffs: [SnapshotDiff]
    /// Set in the snapshot the Mac leaves as it goes.
    public var absence: MacAbsence?

    public init(board: Board, details: [WorkDetail] = [], diffs: [SnapshotDiff] = [], absence: MacAbsence? = nil) {
        self.board = board
        self.details = details
        self.diffs = diffs
        self.absence = absence
    }
}

/// A diff in a snapshot, and the work it's of.
public struct SnapshotDiff: Sendable, Equatable, Codable {
    public var work: WorkID
    public var diff: FileDiff

    public init(work: WorkID, diff: FileDiff) {
        self.work = work
        self.diff = diff
    }
}

/// A notification's text, encrypted in the push that carries it.
public struct AlertContent: Sendable, Equatable, Codable {
    public var title: String
    public var body: String
    /// The work a tap opens.
    public var work: WorkID?

    public init(title: String, body: String, work: WorkID?) {
        self.title = title
        self.body = body
        self.work = work
    }
}

/// What the Live Activity shows: the work that's changing now. It has to
/// fit a push (4 KB, encrypted and in base64), so it's a few rows.
public struct ActivityContent: Sendable, Equatable, Codable {
    public struct Row: Sendable, Equatable, Codable, Identifiable {
        public var id: WorkID
        public var title: String
        public var head: WorkHead?
        public var changes: ChangeCounts?

        public init(id: WorkID, title: String, head: WorkHead?, changes: ChangeCounts?) {
            self.id = id
            self.title = title
            self.head = head
            self.changes = changes
        }
    }

    /// The most rows it holds.
    public static let rowLimit = 3

    public var asOf: Date
    public var macName: String
    /// How many pieces of work are changing now; `rows` has the first few.
    public var changingCount: Int
    public var rows: [Row]

    public init(asOf: Date, macName: String, changingCount: Int, rows: [Row]) {
        self.asOf = asOf
        self.macName = macName
        self.changingCount = changingCount
        self.rows = rows
    }
}
