// Everything received, on disk, so the app opens on what it last had and
// what was read opens again without the Mac. A folder for the pairing, and
// in it one for each piece of work, which goes when the work leaves the
// board. Files are readable from the first unlock after a restart, and
// stay out of backups.

import CryptoKit
import EspalierLink
import EspalierPhoneData
import Foundation
import os

nonisolated private let logger = Logger(subsystem: "dev.abdeen.espalier.ios", category: "cache")

/// What the cache had when the app opened.
nonisolated struct CachedLink: Sendable, Equatable {
    var board: Board?
    var details: [WorkID: WorkDetail] = [:]
    var notes = PhoneNotes()
}

/// What the iPhone keeps of its own beside what the Mac sent.
nonisolated struct PhoneNotes: Sendable, Equatable, Codable {
    /// The latest activity of each piece of work the last time it was open
    /// here.
    var seen: [String: Date] = [:]
    /// Viewed marks the Mac hasn't shown it has.
    var marks: [PendingMark] = []
    /// When the Mac was last known to leave, and why.
    var absence: LinkAbsence?
}

/// A viewed mark made here, until the Mac's own says the same.
nonisolated struct PendingMark: Sendable, Equatable, Codable {
    var work: WorkID
    var file: FileID
    /// The content that was marked: the mark is moot once it changes.
    var contentID: String
    var isViewed: Bool
}

/// A commit's files, as the Mac sent them.
nonisolated public struct CommitDetail: Sendable, Equatable, Codable {
    public var commit: CommitSummary
    public var files: [WorkFile]
}

actor LinkCache {
    private let root: URL
    private let directory: URL
    /// Whether the pairing ended: nothing's kept from then on.
    private var isClosed = false

    /// - Parameter root: The folder all pairings' caches are in.
    init(root: URL, channel: ChannelID) {
        self.root = root
        directory = root.appending(component: channel.description)
    }

    /// Reads what's kept, and removes any other pairing's.
    func open() -> CachedLink {
        guard !isClosed else {
            return CachedLink()
        }
        for other in contents(of: root) where other.lastPathComponent != directory.lastPathComponent {
            try? FileManager.default.removeItem(at: other)
        }
        make(directory)
        var cached = CachedLink()
        cached.board = read(Board.self, directory.appending(component: "board.json"))
        cached.notes = read(PhoneNotes.self, directory.appending(component: "notes.json")) ?? PhoneNotes()
        for work in contents(of: worksDirectory) {
            if let detail = read(WorkDetail.self, work.appending(component: Self.detailName)) {
                cached.details[detail.id] = detail
            }
        }
        return cached
    }

    /// Keeps a board, and forgets the work that isn't on it.
    func save(_ board: Board) {
        write(board, directory.appending(component: "board.json"))
        let kept = Set(board.work.map { Self.name($0.id.rawValue) })
        for work in contents(of: worksDirectory) where !kept.contains(work.lastPathComponent) {
            try? FileManager.default.removeItem(at: work)
        }
    }

    func save(_ notes: PhoneNotes) {
        write(notes, directory.appending(component: "notes.json"))
    }

    /// Keeps a piece of work's detail, and forgets the diffs of content it
    /// no longer has.
    func save(_ detail: WorkDetail) {
        let folder = folder(detail.id)
        write(detail, folder.appending(component: Self.detailName))
        let kept = Set(detail.files.map { Self.diffName($0.id, contentID: $0.contentID) })
        for file in contents(of: folder) where file.lastPathComponent.hasPrefix("diff-") && !kept.contains(file.lastPathComponent) {
            try? FileManager.default.removeItem(at: file)
        }
    }

    func save(_ diff: FileDiff, work: WorkID) {
        write(diff, folder(work).appending(component: Self.diffName(diff.file, contentID: diff.contentID)))
    }

    func diff(work: WorkID, file: FileID, contentID: String) -> FileDiff? {
        read(FileDiff.self, folder(work).appending(component: Self.diffName(file, contentID: contentID)))
    }

    func save(_ detail: CommitDetail, work: WorkID) {
        write(detail, folder(work).appending(component: "commit-\(Self.name(detail.commit.sha))"))
    }

    func commit(work: WorkID, sha: String) -> CommitDetail? {
        read(CommitDetail.self, folder(work).appending(component: "commit-\(Self.name(sha))"))
    }

    func save(_ diff: FileDiff, work: WorkID, sha: String) {
        write(diff, commitDiffFile(work, sha, diff.file))
    }

    func commitDiff(work: WorkID, sha: String, file: FileID) -> FileDiff? {
        read(FileDiff.self, commitDiffFile(work, sha, file))
    }

    /// Forgets all of this pairing's, and keeps nothing more.
    func close() {
        isClosed = true
        try? FileManager.default.removeItem(at: directory)
    }

    // MARK: Files

    private static let detailName = "detail.json"

    private var worksDirectory: URL {
        directory.appending(component: "work")
    }

    private func folder(_ work: WorkID) -> URL {
        worksDirectory.appending(component: Self.name(work.rawValue))
    }

    private func commitDiffFile(_ work: WorkID, _ sha: String, _ file: FileID) -> URL {
        folder(work).appending(component: "commitdiff-\(Self.name("\(sha) \(file.rawValue)"))")
    }

    private static func diffName(_ file: FileID, contentID: String) -> String {
        "diff-\(name("\(file.rawValue) \(contentID)"))"
    }

    /// A file name for an identifier, whatever is in it.
    private static func name(_ identifier: String) -> String {
        SHA256.hash(data: Data(identifier.utf8)).prefix(16).map { String(format: "%02x", $0) }.joined()
    }

    private func contents(of folder: URL) -> [URL] {
        (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
    }

    private func make(_ folder: URL) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var root = root
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? root.setResourceValues(values)
    }

    private func read<Value: Decodable>(_ type: Value.Type, _ file: URL) -> Value? {
        guard let data = try? Data(contentsOf: file) else {
            return nil
        }
        return try? JSONDecoder().decode(type, from: data)
    }

    private func write(_ value: some Encodable, _ file: URL) {
        guard !isClosed else {
            return
        }
        do {
            let data = try JSONEncoder().encode(value)
            do {
                try data.write(to: file, options: .protectedUntilFirstUnlock)
            } catch CocoaError.fileNoSuchFile {
                make(file.deletingLastPathComponent())
                try data.write(to: file, options: .protectedUntilFirstUnlock)
            }
        } catch {
            logger.error("Couldn't keep \(file.lastPathComponent, privacy: .public): \(error.localizedDescription, privacy: .public)")
        }
    }
}
