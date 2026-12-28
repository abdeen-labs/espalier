// The reader: what it loads, how a file changing under it is handled, and
// marking files viewed.

import EspalierLink
import Foundation
import TestSupport
import Testing

@testable import EspalierPhone

@MainActor
private final class Source: ReaderSource {
    var hasMarks: Bool { true }
    var failure: LinkRequestFailure?
    var linesPerFile = 1
    private(set) var asked: [String] = []
    private(set) var marked: [String] = []

    func diff(_ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff {
        asked.append(file.path)
        if let failure {
            throw failure
        }
        let line = LinkLine(kind: .added, oldNumber: nil, newNumber: 1, text: file.contentID)
        return FileDiff(
            file: file.id, contentID: file.contentID,
            content: .text(TextDiffContent(hunks: [LinkHunk(header: "", lines: Array(repeating: line, count: linesPerFile))]))
        )
    }

    func setViewed(_ isViewed: Bool, _ file: FileID, contentID: String) {
        marked.append("\(file.rawValue) \(contentID) \(isViewed)")
    }
}

@MainActor
@Suite(.hangGuard(minutes: 5))
struct ReaderModelTests {
    private let source = Source()

    private func file(_ path: String, content: String = "1", mark: ViewedMark = .notViewed) -> WorkFile {
        WorkFile(id: FileID(rawValue: path), path: path, status: .modified, additions: 1, deletions: 0, contentID: content, mark: mark)
    }

    private func id(_ path: String) -> FileID {
        FileID(rawValue: path)
    }

    private func section(_ model: ReaderModel, _ path: String) -> ReaderSection? {
        model.sections.first { $0.file.path == path }
    }

    /// A reader with its first files loaded.
    private func reader(_ files: [WorkFile], start: String? = nil) async -> ReaderModel {
        let model = ReaderModel(source: source, files: files, start: start.map(id))
        model.load()
        await waitUntilObserved { section(model, model.currentSection?.file.path ?? "")?.diff != nil }
        return model
    }

    @Test func startsAtTheFirstFileNotViewed() {
        let files = [file("a", mark: .viewed), file("b", mark: .changedSince), file("c")]
        #expect(ReaderModel(source: source, files: files, start: nil).current == id("b"))
        #expect(ReaderModel(source: source, files: files, start: id("c")).current == id("c"))
        #expect(ReaderModel(source: source, files: [files[0]], start: nil).current == id("a"))
        #expect(ReaderModel(source: source, files: [], start: nil).current == nil)
    }

    @Test func loadsAroundTheScreenTheNearestFirst() async {
        let files = (0..<9).map { file("\($0)") }
        let model = await reader(files, start: "4")
        await waitUntilObserved { model.sections.count { $0.diff != nil } == 5 }
        #expect(source.asked.first == "4")
        #expect(Set(source.asked) == ["2", "3", "4", "5", "6"])
        #expect(source.asked.count == 5)
    }

    @Test func letsGoOfLongFilesFarFromTheScreen() async {
        source.linesPerFile = ReaderModel.lineBudget / 2 + 1
        let model = await reader((0..<8).map { file("\($0)") }, start: "0")
        await waitUntilObserved { section(model, "2")?.diff != nil }
        model.show([id("6")])
        await waitUntilObserved { section(model, "4")?.diff != nil && section(model, "7")?.diff != nil }
        #expect(section(model, "0")?.diff == nil)
        #expect(section(model, "6")?.diff != nil)
        // Going back asks for it again.
        model.show([id("0")])
        await waitUntilObserved { section(model, "0")?.diff != nil }
    }

    @Test func aFileThatChangesWhileItIsReadKeepsItsText() async {
        let model = await reader([file("a"), file("b")])
        await waitUntilObserved { section(model, "b")?.diff != nil }
        model.update([file("a", content: "2"), file("b", content: "2")])
        await waitUntilObserved { section(model, "a")?.newer != nil && section(model, "b")?.diff?.contentID == "2" }
        #expect(section(model, "a")?.diff?.contentID == "1")
        #expect(section(model, "a")?.isOutdated == true)
        // Marking it is about what was read.
        _ = model.markViewed()
        #expect(source.marked == ["a 1 true"])
        model.showNewer(id("a"))
        #expect(section(model, "a")?.diff?.contentID == "2")
        #expect(section(model, "a")?.isOutdated == false)
    }

    @Test func aNewVersionTakesItsPlaceOnceOffTheScreen() async {
        let model = await reader([file("a"), file("b")])
        model.update([file("a", content: "2"), file("b")])
        await waitUntilObserved { section(model, "a")?.newer != nil }
        model.show([id("b")])
        #expect(section(model, "a")?.diff?.contentID == "2")
    }

    @Test func aFileThatIsGoneStaysWhileItIsOnScreen() async {
        let model = await reader([file("a"), file("b"), file("c")], start: "b")
        model.update([file("0"), file("a"), file("c")])
        #expect(model.sections.map(\.file.path) == ["0", "a", "b", "c"])
        #expect(section(model, "b")?.isGone == true)
        model.show([id("c")])
        #expect(model.sections.map(\.file.path) == ["0", "a", "c"])
    }

    @Test func whatFailedIsAskedForAgain() async {
        source.failure = .notConnected
        let model = ReaderModel(source: source, files: [file("a")], start: nil)
        model.load()
        await waitUntilObserved { section(model, "a")?.state == .failed(.notConnected) }
        model.load()
        #expect(source.asked.count == 1)
        source.failure = nil
        model.retry()
        await waitUntilObserved { section(model, "a")?.diff != nil }
        #expect(section(model, "a")?.state == .idle)
    }

    @Test func markingGoesToTheNextFileNotViewed() async {
        let model = await reader([file("a"), file("b", mark: .viewed), file("c"), file("d", mark: .viewed)], start: "c")
        // Around the end, to the start.
        #expect(model.markViewed() == id("a"))
        model.update([file("a"), file("b", mark: .viewed), file("c", mark: .viewed), file("d", mark: .viewed)])
        model.show([id("a")])
        #expect(model.markViewed() == nil)
        #expect(model.neighbor(1) == id("b"))
        #expect(model.neighbor(-1) == nil)
    }
}
