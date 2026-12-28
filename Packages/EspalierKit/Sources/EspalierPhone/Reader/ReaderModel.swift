// The diffs of a piece of work, or of one of its commits, read as one long
// page: every file in order, their diffs loaded around the one on screen
// and let go again when far from it. A file that changes while it's on
// screen keeps what's being read, and offers the new version.

import EspalierLink
import Foundation
import Observation

/// Where a reader's files and diffs come from.
public protocol ReaderSource {
    /// Whether its files can be marked viewed.
    var hasMarks: Bool { get }
    func diff(_ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff
    func setViewed(_ isViewed: Bool, _ file: FileID, contentID: String)
}

/// A piece of work's changes from its base.
public struct WorkSource: ReaderSource {
    let link: LinkModel
    let work: WorkID

    public var hasMarks: Bool { true }

    public func diff(_ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff {
        try await link.diff(work, file)
    }

    public func setViewed(_ isViewed: Bool, _ file: FileID, contentID: String) {
        link.setViewed(isViewed, work: work, file: file, contentID: contentID)
    }
}

/// A commit's changes.
public struct CommitSource: ReaderSource {
    let link: LinkModel
    let work: WorkID
    let sha: String

    public var hasMarks: Bool { false }

    public func diff(_ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff {
        try await link.commitDiff(work, sha: sha, file)
    }

    public func setViewed(_ isViewed: Bool, _ file: FileID, contentID: String) {}
}

/// A file in the reader.
public struct ReaderSection: Identifiable, Equatable {
    public enum State: Equatable {
        /// Not asked for yet, or let go; `diff` may still be on screen.
        case idle
        case loading
        case failed(LinkRequestFailure)
    }

    public var file: WorkFile
    /// What's shown.
    public var diff: FileDiff?
    /// A newer version, here and not shown.
    var newer: FileDiff?
    public var state: State = .idle
    /// Whether it's no longer among the work's changes, and stays while
    /// it's on screen.
    public var isGone = false

    public var id: FileID { file.id }

    init(file: WorkFile) {
        self.file = file
    }

    /// Whether what's shown isn't the file's content now.
    public var isOutdated: Bool {
        diff.map { $0.contentID != file.contentID } ?? false
    }
}

@Observable
public final class ReaderModel {
    public private(set) var sections: [ReaderSection] = []
    /// The file at the top of the screen.
    public private(set) var current: FileID?
    @ObservationIgnored private var visible: [FileID] = []
    @ObservationIgnored private let source: any ReaderSource
    @ObservationIgnored private var loads: [FileID: Task<Void, Never>] = [:]

    /// Files loaded past each end of the screen.
    static let margin = 2
    /// Diffs asked for at once.
    static let loadLimit = 3
    /// The most lines kept of files that are off the screen.
    static let lineBudget = 30_000

    public init(source: any ReaderSource, files: [WorkFile], start: FileID?) {
        self.source = source
        sections = files.map(ReaderSection.init)
        let start = start.flatMap { id in files.first { $0.id == id } } ?? files.first { $0.mark != .viewed } ?? files.first
        current = start?.id
        visible = start.map { [$0.id] } ?? []
    }

    public var hasMarks: Bool { source.hasMarks }

    public var currentSection: ReaderSection? {
        sections.first { $0.id == current }
    }

    // MARK: What's on screen

    /// The files on screen, in order, the one at the top first.
    public func show(_ files: [FileID]) {
        guard !files.isEmpty, files != visible else {
            return
        }
        visible = files
        if current != files.first {
            current = files.first
        }
        settleOffscreen()
        load()
    }

    /// Lets what changed while it was read take its place, once it's off
    /// the screen.
    private func settleOffscreen() {
        if sections.contains(where: { $0.isGone && !isVisible($0.id) }) {
            sections.removeAll { $0.isGone && !isVisible($0.id) }
        }
        for index in sections.indices where !isVisible(sections[index].id) {
            if let newer = sections[index].newer {
                sections[index].diff = newer
                sections[index].newer = nil
            }
        }
    }

    private func isVisible(_ file: FileID) -> Bool {
        visible.contains(file)
    }

    /// The work's files changed.
    public func update(_ files: [WorkFile]) {
        var shown = Dictionary(sections.map { ($0.id, $0) }) { first, _ in first }
        var updated = files.map { file in
            guard var section = shown.removeValue(forKey: file.id) else {
                return ReaderSection(file: file)
            }
            if section.file.contentID != file.contentID, case .failed = section.state {
                section.state = .idle
            }
            section.file = file
            section.isGone = false
            if section.newer?.contentID != file.contentID {
                section.newer = nil
            }
            return section
        }
        // A file that's gone stays after the one it followed while it's on
        // screen.
        for (index, section) in sections.enumerated() where shown[section.id] != nil && isVisible(section.id) {
            var section = section
            section.isGone = true
            let before = sections[..<index].last { previous in updated.contains { $0.id == previous.id } }
            let place = before.flatMap { before in updated.firstIndex { $0.id == before.id } }.map { $0 + 1 } ?? 0
            updated.insert(section, at: place)
        }
        guard updated != sections else {
            return
        }
        sections = updated
        load()
    }

    // MARK: Loading

    /// Loads around the screen, the nearest first.
    public func load() {
        for file in wanted() where loads[file.id] == nil && loads.count < Self.loadLimit {
            setState(.loading, file.id)
            loads[file.id] = Task {
                await load(file)
                loads[file.id] = nil
                load()
            }
        }
        release()
    }

    private func load(_ file: WorkFile) async {
        do {
            let diff = try await source.diff(file)
            guard let index = index(file.id) else {
                return
            }
            sections[index].state = .idle
            if sections[index].diff == nil || !isVisible(file.id) || diff.contentID == sections[index].diff?.contentID {
                sections[index].diff = diff
                sections[index].newer = nil
            } else {
                sections[index].newer = diff
            }
            if diff.contentID != sections[index].file.contentID {
                // It changed on the way: its detail is on its way too.
                sections[index].file.contentID = diff.contentID
            }
        } catch {
            setState(error == .notConnected ? .failed(.notConnected) : .failed(error), file.id)
        }
    }

    /// The files to load: those on screen and a few on each side that don't
    /// have their content.
    private func wanted() -> [WorkFile] {
        let indices = sections.indices.filter { isVisible(sections[$0].id) }
        guard let first = indices.first, let last = indices.last else {
            return []
        }
        let after = (last + 1)..<min(last + 1 + Self.margin, sections.count)
        let before = (max(first - Self.margin, 0)..<first).reversed()
        return (indices + after + before).compactMap { index in
            let section = sections[index]
            guard !section.isGone, section.state == .idle, (section.newer ?? section.diff)?.contentID != section.file.contentID else {
                return nil
            }
            return section.file
        }
    }

    /// Lets go of the diffs farthest from the screen, past the lines kept.
    private func release() {
        guard let middle = sections.firstIndex(where: { isVisible($0.id) }) else {
            return
        }
        var lines = 0
        for index in sections.indices.sorted(by: { abs($0 - middle) < abs($1 - middle) }) {
            guard let diff = sections[index].diff else {
                continue
            }
            lines += diff.lineCount
            if lines > Self.lineBudget, !isVisible(sections[index].id), abs(index - middle) > Self.margin {
                sections[index].diff = nil
                sections[index].newer = nil
            }
        }
    }

    /// Asks again for what failed: the Mac is there again, or the user said
    /// to.
    public func retry(_ file: FileID? = nil) {
        for index in sections.indices where file == nil || sections[index].id == file {
            if case .failed = sections[index].state {
                sections[index].state = .idle
            }
        }
        load()
    }

    private func setState(_ state: ReaderSection.State, _ file: FileID) {
        if let index = index(file) {
            sections[index].state = state
        }
    }

    private func index(_ file: FileID) -> Int? {
        sections.firstIndex { $0.id == file }
    }

    /// Shows the version of a file that came while it was being read.
    public func showNewer(_ file: FileID) {
        guard let index = index(file) else {
            return
        }
        if let newer = sections[index].newer {
            sections[index].diff = newer
            sections[index].newer = nil
        } else {
            sections[index].diff = nil
            retry(file)
        }
    }

    // MARK: Moving and marking

    /// The file before the one at the top, or after it.
    public func neighbor(_ offset: Int) -> FileID? {
        guard let current = current.flatMap(index) else {
            return nil
        }
        let next = current + offset
        return sections.indices.contains(next) ? sections[next].id : nil
    }

    /// Marks the file at the top viewed. Returns the next one that isn't,
    /// after it and then from the start; nil once all are.
    public func markViewed() -> FileID? {
        guard let start = current.flatMap(index) else {
            return nil
        }
        let section = sections[start]
        source.setViewed(true, section.id, contentID: section.diff?.contentID ?? section.file.contentID)
        let rest = sections[(start + 1)...] + sections[..<start]
        return rest.first { $0.file.mark != .viewed && !$0.isGone }?.id
    }

    /// Takes the mark off the file at the top.
    public func markNotViewed() {
        if let section = currentSection {
            source.setViewed(false, section.id, contentID: section.file.contentID)
        }
    }
}

nonisolated extension FileDiff {
    /// How many lines of text it has.
    var lineCount: Int {
        if case .text(let text) = content {
            text.hunks.reduce(0) { $0 + $1.lines.count }
        } else {
            0
        }
    }
}
