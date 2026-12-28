// One piece of work opened on the iPhone: everything its branch changes
// from its base, its commits, and the diffs, already parsed and colored by
// the Mac.

import Foundation

/// A piece of work's changes as a whole: the files its commits and its
/// uncommitted changes change from the base, as the Mac's All Work lists
/// them.
public struct WorkDetail: Sendable, Equatable, Codable, Identifiable {
    public var id: WorkID
    public var asOf: Date
    /// The branch its work is compared with ("main"); nil without one, when
    /// only the uncommitted changes are listed.
    public var baseName: String?
    /// The commits since the base, the newest first.
    public var commits: [CommitSummary]
    /// How many commits there are since the base; `commits` may have fewer.
    public var commitCount: Int
    /// The files, sorted by path.
    public var files: [WorkFile]
    /// Whether any of it isn't committed.
    public var hasUncommittedChanges: Bool

    public init(
        id: WorkID,
        asOf: Date,
        baseName: String?,
        commits: [CommitSummary],
        commitCount: Int,
        files: [WorkFile],
        hasUncommittedChanges: Bool
    ) {
        self.id = id
        self.asOf = asOf
        self.baseName = baseName
        self.commits = commits
        self.commitCount = commitCount
        self.files = files
        self.hasUncommittedChanges = hasUncommittedChanges
    }

    /// The files' lines in all.
    public var counts: ChangeCounts {
        ChangeCounts(
            files: files.count,
            additions: files.reduce(0) { $0 + ($1.additions ?? 0) },
            deletions: files.reduce(0) { $0 + ($1.deletions ?? 0) }
        )
    }

    public var viewedCount: Int {
        files.count { $0.mark == .viewed }
    }
}

/// A file's identifier among its work's or commit's files: made by the Mac
/// from its path, ASCII.
public struct FileID: Hashable, Sendable, Codable, RawRepresentable {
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

/// Whether the user has viewed a file.
public enum ViewedMark: String, Sendable, Codable {
    case notViewed
    case viewed
    /// Viewed, and changed since.
    case changedSince
}

/// A changed file.
public struct WorkFile: Sendable, Equatable, Codable, Identifiable {
    public var id: FileID
    /// Its path in the repository.
    public var path: String
    /// The path it was renamed or copied from.
    public var oldPath: String?
    public var status: FileStatus
    /// Lines added and deleted; nil for a binary file.
    public var additions: Int?
    public var deletions: Int?
    /// What its content is now: a diff loaded for this ID is this file's
    /// until the ID changes.
    public var contentID: String
    public var mark: ViewedMark
    /// Whether some of its changes aren't committed.
    public var isUncommitted: Bool
    /// When it was last written; nil for a deleted file.
    public var changedAt: Date?

    public init(
        id: FileID,
        path: String,
        oldPath: String? = nil,
        status: FileStatus,
        additions: Int?,
        deletions: Int?,
        contentID: String,
        mark: ViewedMark = .notViewed,
        isUncommitted: Bool = false,
        changedAt: Date? = nil
    ) {
        self.id = id
        self.path = path
        self.oldPath = oldPath
        self.status = status
        self.additions = additions
        self.deletions = deletions
        self.contentID = contentID
        self.mark = mark
        self.isUncommitted = isUncommitted
        self.changedAt = changedAt
    }

    /// Its name, without its folder.
    public var name: String {
        path.split(separator: "/", omittingEmptySubsequences: true).last.map(String.init) ?? path
    }

    /// Its folder in the repository; empty at the top.
    public var folder: String {
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        return parts.dropLast().joined(separator: "/")
    }
}

/// A commit, as a list shows it.
public struct CommitSummary: Sendable, Equatable, Codable, Identifiable {
    public var sha: String
    public var summary: String
    public var body: String
    public var authorName: String
    public var date: Date
    /// Whether it's only on the Mac: no remote has it.
    public var isLocal: Bool

    public var id: String { sha }

    public init(sha: String, summary: String, body: String, authorName: String, date: Date, isLocal: Bool) {
        self.sha = sha
        self.summary = summary
        self.body = body
        self.authorName = authorName
        self.date = date
        self.isLocal = isLocal
    }
}

/// A file's diff.
public struct FileDiff: Sendable, Equatable, Codable {
    public enum Content: Sendable, Equatable, Codable {
        case text(TextDiffContent)
        case image(ImageDiffContent)
        case binary
        /// A submodule, from one commit to another.
        case submodule(old: String?, new: String?)
        /// Too large to send.
        case tooLarge
        /// Git's diff of it can't be shown.
        case unrenderable
    }

    public var file: FileID
    /// The file's `contentID` when the diff was made.
    public var contentID: String
    public var content: Content

    public init(file: FileID, contentID: String, content: Content) {
        self.file = file
        self.contentID = contentID
        self.content = content
    }
}

/// A text file's diff, in hunks.
public struct TextDiffContent: Sendable, Equatable, Codable {
    public var hunks: [LinkHunk]
    /// Lines past the most the Mac sends, left out at the end.
    public var omittedLineCount: Int
    /// Whether it has invisible bidirectional characters.
    public var hasHiddenBidiCharacters: Bool

    public init(hunks: [LinkHunk], omittedLineCount: Int = 0, hasHiddenBidiCharacters: Bool = false) {
        self.hunks = hunks
        self.omittedLineCount = omittedLineCount
        self.hasHiddenBidiCharacters = hasHiddenBidiCharacters
    }
}

/// An image's sides, no larger than a phone shows; nil where there's none.
public struct ImageDiffContent: Sendable, Equatable, Codable {
    public var old: Data?
    public var new: Data?

    public init(old: Data?, new: Data?) {
        self.old = old
        self.new = new
    }
}

/// A hunk: git's header line, then its lines.
public struct LinkHunk: Sendable, Equatable, Codable {
    /// Git's own line: "@@ -12,7 +12,12 @@ final class TideStore".
    public var header: String
    public var lines: [LinkLine]

    public init(header: String, lines: [LinkLine]) {
        self.header = header
        self.lines = lines
    }
}

/// A line of a diff.
public struct LinkLine: Sendable, Equatable, Codable {
    public enum Kind: String, Sendable, Codable {
        case context = "c"
        case added = "a"
        case deleted = "d"
    }

    public var kind: Kind
    public var oldNumber: Int?
    public var newNumber: Int?
    /// The line, without its marker or line ending.
    public var text: String
    /// What changed inside it, beside the line it replaces or was replaced
    /// by.
    public var changed: [LinkRange]
    /// Its syntax color, for the parts that have one.
    public var tokens: [LinkToken]
    /// Whether the file ends here without a newline.
    public var hasNoTrailingNewline: Bool

    enum CodingKeys: String, CodingKey {
        case kind = "k", oldNumber = "o", newNumber = "n", text = "t", changed = "c", tokens = "s", hasNoTrailingNewline = "e"
    }

    public init(
        kind: Kind,
        oldNumber: Int?,
        newNumber: Int?,
        text: String,
        changed: [LinkRange] = [],
        tokens: [LinkToken] = [],
        hasNoTrailingNewline: Bool = false
    ) {
        self.kind = kind
        self.oldNumber = oldNumber
        self.newNumber = newNumber
        self.text = text
        self.changed = changed
        self.tokens = tokens
        self.hasNoTrailingNewline = hasNoTrailingNewline
    }
}

/// A range of a line's UTF-16 code units.
public struct LinkRange: Sendable, Hashable, Codable {
    public var location: Int
    public var length: Int

    public init(location: Int, length: Int) {
        self.location = location
        self.length = length
    }

    public init(from decoder: any Decoder) throws {
        var container = try decoder.unkeyedContainer()
        location = try container.decode(Int.self)
        length = try container.decode(Int.self)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.unkeyedContainer()
        try container.encode(location)
        try container.encode(length)
    }
}

/// A colored range of a line.
public struct LinkToken: Sendable, Hashable, Codable {
    public var range: LinkRange
    public var kind: LinkTokenKind

    public init(range: LinkRange, kind: LinkTokenKind) {
        self.range = range
        self.kind = kind
    }

    public init(from decoder: any Decoder) throws {
        var container = try decoder.unkeyedContainer()
        range = LinkRange(location: try container.decode(Int.self), length: try container.decode(Int.self))
        kind = try container.decode(LinkTokenKind.self)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.unkeyedContainer()
        try container.encode(range.location)
        try container.encode(range.length)
        try container.encode(kind)
    }
}

/// The kinds of code Espalier's theme colors.
public enum LinkTokenKind: String, Sendable, Codable, CaseIterable {
    case keyword = "k"
    case string = "s"
    case comment = "c"
    case number = "n"
    case type = "t"
    case function = "f"
    case punctuation = "p"
}
