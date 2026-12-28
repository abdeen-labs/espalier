// The work an iPhone is shown, loaded from real repositories: a worktree's
// files whatever happened to them, its commits, its diffs, and what's never
// read or written on the way.

import AppKit
@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@Suite("iPhone work", .offline, .hangGuard(minutes: 5)) @MainActor
struct PhoneWorkTests {
    /// A clone of an `origin` with `files` on `main`, and its record.
    private func repository(_ files: [String: String]) async throws -> (repository: Repository, record: RepositoryRecord) {
        let (local, _) = try await setupRepositoryWithRemote()
        for (path, contents) in files.sorted(by: { $0.key < $1.key }) {
            try write(path, contents, in: local)
        }
        try await runGit(["add", "-A"], local)
        try await runGit(["commit", "-q", "-m", "Files"], local)
        try await runGit(["push", "-q", "origin", "main"], local)
        try await runGit(["checkout", "-q", "-b", "feature"], local)
        return (local, RepositoryRecord(id: RepositoryID(), path: local.path))
    }

    private func load(_ repository: Repository, _ record: RepositoryRecord) async throws -> LoadedWork {
        try #require(try await loadWork(PhoneWorkRequest(path: repository.path, record: record, remoteNames: ["origin"])))
    }

    private func diff(_ work: LoadedWork, _ path: String) async throws -> FileDiff {
        let file = try #require(work.files.first { $0.change.path == path })
        return try await loadPhoneDiff(work.repository, file.change, .workingTree(since: work.comparedWith), presentation: PlainPhonePresentation())
    }

    private func lines(_ diff: FileDiff) throws -> [LinkLine] {
        guard case .text(let text) = diff.content else {
            throw TestSupportError("Not a text diff: \(diff.content)")
        }
        return text.hunks.flatMap(\.lines)
    }

    @Test("lists what was committed, staged, changed, added, renamed, and deleted since the base, and reads nothing but that")
    func files() async throws {
        let kept = (1...20).map { "line \($0)\n" }.joined()
        let (local, record) = try await repository([
            "committed.txt": "a\n", "staged.txt": "a\n", "unstaged.txt": "a\n", "old name.txt": kept, "deleted.txt": "a\nb\n", "same.txt": "a\n",
        ])
        try write("committed.txt", "a\nb\n", in: local)
        try await runGit(["commit", "-q", "-am", "First\n\nWhy."], local)
        try write("staged.txt", "b\n", in: local)
        try await runGit(["mv", "old name.txt", "new name.txt"], local)
        try await runGit(["add", "staged.txt"], local)
        try write("unstaged.txt", "a\nc\n", in: local)
        try FileManager.default.removeItem(atPath: POSIXPath.join(local.path, "deleted.txt"))
        for pattern in PatternPath.all {
            try write("untracked/" + pattern.name, "1\n2\n3\n", in: local)
            try write("untracked/" + pattern.decoy, "1\n", in: local)
        }

        let before = try await state(of: local)
        let work = try await load(local, record)
        for file in work.files {
            _ = try await diff(work, file.change.path)
        }
        #expect(try await state(of: local) == before)

        #expect(work.baseName == "main")
        #expect(work.hasUncommittedChanges)
        #expect(work.commits.map(\.summary) == ["First"])
        #expect(work.commits.map(\.body) == ["Why."])
        #expect(work.commits.map(\.isLocal) == [true])

        func summary(_ path: String) throws -> WorkFile {
            try #require(work.files.first { $0.change.path == path }, "No \(path)").summary
        }
        let committed = try summary("committed.txt")
        #expect(committed.status == .modified && committed.additions == 1 && committed.deletions == 0 && !committed.isUncommitted)
        #expect(committed.changedAt != nil)
        #expect(try summary("staged.txt").isUncommitted)
        #expect(try summary("unstaged.txt").additions == 1)
        let renamed = try summary("new name.txt")
        #expect(renamed.status == .renamed && renamed.oldPath == "old name.txt" && renamed.isUncommitted)
        let deleted = try summary("deleted.txt")
        #expect(deleted.status == .deleted && deleted.deletions == 2 && deleted.changedAt == nil)
        #expect(!work.files.contains { $0.change.path == "same.txt" })
        for pattern in PatternPath.all {
            let file = try summary("untracked/" + pattern.name)
            #expect(file.status == .added && file.additions == 3 && file.isUncommitted)
            // Its own three lines, not the file its name matches as a pattern.
            #expect(try lines(await diff(work, "untracked/" + pattern.name)).map(\.text) == ["1", "2", "3"])
        }
        #expect(Set(work.files.map(\.summary.id)).count == work.files.count)
    }

    /// The index's bytes, the refs, HEAD, and the working tree's files.
    private func state(of repository: Repository) async throws -> [String] {
        let git = POSIXPath.join(repository.path, ".git")
        let index = try Data(contentsOf: URL(filePath: POSIXPath.join(git, "index")))
        let paths = try #require(FileManager.default.enumerator(atPath: repository.path)).compactMap { $0 as? String }.sorted()
        return [
            index.base64EncodedString(),
            try String(contentsOf: URL(filePath: POSIXPath.join(git, "HEAD")), encoding: .utf8),
            try await runGit(["for-each-ref"], repository),
            paths.joined(separator: "\n"),
        ]
    }

    @Test("without commits since the base, on a detached HEAD, and before the first commit, it's the uncommitted changes")
    func uncommittedOnly() async throws {
        let (local, record) = try await repository(["a.txt": "a\n"])
        try write("a.txt", "b\n", in: local)
        let onBranch = try await load(local, record)
        #expect(onBranch.files.map(\.change.path) == ["a.txt"])
        #expect(onBranch.commitCount == 0)

        try await runGit(["checkout", "-q", "--detach"], local)
        let detached = try await load(local, record)
        #expect(detached.files.map(\.change.path) == ["a.txt"])
        #expect(detached.baseName == nil)

        let unborn = try setupEmptyRepository()
        try write("staged.txt", "1\n2\n", in: unborn)
        try await runGit(["add", "staged.txt"], unborn)
        try write("untracked.txt", "1\n", in: unborn)
        let first = try await load(unborn, RepositoryRecord(id: RepositoryID(), path: unborn.path))
        #expect(first.files.map(\.change.path).sorted() == ["staged.txt", "untracked.txt"])
        #expect(first.files.compactMap(\.summary.additions).sorted() == [1, 2])

        let gone = PhoneWorkRequest(path: POSIXPath.join(local.path, "nowhere"), record: record, remoteNames: [])
        #expect(try await loadWork(gone) == nil)
    }

    @Test("a commit's files and their diffs are the commit's, whatever the working tree has")
    func commits() async throws {
        let (local, record) = try await repository(["a.txt": "a\n"])
        try write("a.txt", "a\nb\n", in: local)
        try await runGit(["commit", "-q", "-am", "Add b"], local)
        try write("a.txt", "different\n", in: local)
        let work = try await load(local, record)
        let sha = try #require(work.commits.first?.sha)
        let files = try await loadCommitFiles(local, sha)
        #expect(files.map(\.summary.path) == ["a.txt"])
        let file = try #require(files.first)
        #expect(file.summary.additions == 1 && file.summary.deletions == 0)
        let diff = try await loadPhoneDiff(local, file.change, .commit(sha: sha), presentation: PlainPhonePresentation())
        #expect(try lines(diff).map(\.kind) == [.context, .added])
    }

    // MARK: Diffs

    @Test("a long diff sends its first lines and counts the rest; one with a line too long to show sends none")
    func longDiffs() async throws {
        let (local, record) = try await repository(["a.txt": "a\n"])
        try write("long.txt", (0..<6000).map { "\($0)\n" }.joined(), in: local)
        try write("wide.txt", String(repeating: "x", count: 6000) + "\n", in: local)
        let work = try await load(local, record)
        guard case .text(let text) = try await diff(work, "long.txt").content else {
            Issue.record("long.txt isn't text")
            return
        }
        #expect(text.hunks.flatMap(\.lines).count == phoneDiffLineLimit)
        #expect(text.omittedLineCount == 1000)
        #expect(try await diff(work, "wide.txt").content == .tooLarge)
    }

    @Test("an image is sent small, and one that isn't an image as a binary file")
    func images() async throws {
        let (local, record) = try await repository(["a.txt": "a\n"])
        try png(width: 3200, height: 800).write(to: URL(filePath: POSIXPath.join(local.path, "wide.png")))
        try Data([0, 1, 2, 0]).write(to: URL(filePath: POSIXPath.join(local.path, "broken.png")))
        try await runGit(["add", "-A"], local)
        let work = try await load(local, record)
        guard case .image(let image) = try await diff(work, "wide.png").content else {
            Issue.record("wide.png isn't an image")
            return
        }
        #expect(image.old == nil)
        let sent = try #require(image.new.flatMap(NSBitmapImageRep.init(data:)))
        #expect(sent.pixelsWide == phoneImageLimit && sent.pixelsHigh == phoneImageLimit / 4)
        #expect(try await diff(work, "broken.png").content == .binary)
    }

    private func png(width: Int, height: Int) throws -> Data {
        let image = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 3,
            hasAlpha: false, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        return try #require(image.representation(using: .png, properties: [:]))
    }

    @Test("what a symbolic link leads to is never sent, nor is it what tells that the file changed", arguments: [true, false])
    func symbolicLinks(replacesAFile: Bool) async throws {
        let (local, record) = try await repository(["a.txt": "a\n"])
        let secret = try createTempDirectory(prefix: "espalier-secret-")
        let target = POSIXPath.join(secret, "private.png")
        try png(width: 8, height: 8).write(to: URL(filePath: target))
        let link = POSIXPath.join(local.path, "image.png")
        if replacesAFile {
            try png(width: 4, height: 4).write(to: URL(filePath: link))
            try await runGit(["add", "-A"], local)
            try await runGit(["commit", "-q", "-m", "An image"], local)
            try await runGit(["push", "-q", "origin", "feature:main"], local)
            try FileManager.default.removeItem(atPath: link)
        }
        try FileManager.default.createSymbolicLink(atPath: link, withDestinationPath: target)

        let work = try await load(local, record)
        let file = try #require(work.files.first { $0.change.path == "image.png" })
        switch try await diff(work, "image.png").content {
        case .image:
            Issue.record("The link's target was sent")
        case .text(let text):
            // Where it leads, as git has it.
            #expect(text.hunks.flatMap(\.lines).filter { $0.kind == .added }.map(\.text) == [target])
        default:
            break
        }

        // The target changing isn't the link changing, and one that leads
        // nowhere still loads.
        try Data("other".utf8).write(to: URL(filePath: target))
        #expect(try await load(local, record).file(file.summary.id)?.summary.contentID == file.summary.contentID)
        try FileManager.default.removeItem(atPath: target)
        #expect(try await load(local, record).file(file.summary.id)?.summary.contentID == file.summary.contentID)
        let elsewhere = POSIXPath.join(secret, "elsewhere.png")
        try FileManager.default.removeItem(atPath: link)
        try FileManager.default.createSymbolicLink(atPath: link, withDestinationPath: elsewhere)
        #expect(try await load(local, record).file(file.summary.id)?.summary.contentID != file.summary.contentID)
    }

    @Test("a file is read only as a regular file, up to the limit")
    func regularFiles() throws {
        let folder = try createTempDirectory(prefix: "espalier-files-")
        let file = POSIXPath.join(folder, "file")
        try Data("contents".utf8).write(to: URL(filePath: file))
        #expect(try readRegularFile(atPath: file, upTo: 4) == Data("cont".utf8))
        let link = POSIXPath.join(folder, "link")
        try FileManager.default.createSymbolicLink(atPath: link, withDestinationPath: file)
        #expect(try readRegularFile(atPath: link, upTo: 100) == nil)
        let pipe = POSIXPath.join(folder, "pipe")
        #expect(mkfifo(pipe, 0o600) == 0)
        #expect(try readRegularFile(atPath: pipe, upTo: 100) == nil)
        #expect(try readRegularFile(atPath: folder, upTo: 100) == nil)
        #expect(throws: (any Error).self) {
            try readRegularFile(atPath: POSIXPath.join(folder, "missing"), upTo: 100)
        }
    }
}
