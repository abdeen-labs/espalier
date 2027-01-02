// The menu bar item's two processes: what Espalier publishes for the card,
// and the channel between them.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import GitKit
import Observation
import Testing
import TestSupport
@testable import EspalierUI

@Suite("Menu bar") @MainActor
struct MenuBarTests {
    @Observable
    final class Published {
        var content: MenuBarContent?
    }

    private func lines(_ content: MenuBarContent?) -> WorkLineCounts? {
        if case .changing(let counts)? = content?.inProgress.rows.first?.status { counts } else { nil }
    }

    @Test("publishes the work that's changing, and counts its lines only while the card is open", .hangGuard(minutes: 5))
    func source() async throws {
        let harness = try AppHarness(scheduler: ManualScheduler(now: Date()), repositoryIndicators: true)
        let app = await harness.loadedApp()
        let repository = try setupEmptyRepository()
        try await makeCommit(repository, Tree(entries: [TreeEntry(path: "a.txt", contents: "1\n")]))
        try "1\n2\n3\n".write(toFile: POSIXPath.join(repository.path, "a.txt"), atomically: true, encoding: .utf8)
        _ = try await harness.addAndSelect(repository, to: app)
        await app.idle()

        let published = Published()
        let source = MenuBarSource(app: app) { published.content = $0 }
        await waitUntilObserved { published.content?.inProgress.rows.count == 1 }
        #expect(lines(published.content) == nil)
        #expect(published.content?.inProgress.rows.first?.branch?.isDetached == false)

        source.isCardOpen = true
        await waitUntilObserved { lines(published.content) != nil }
        #expect(lines(published.content) == WorkLineCounts(added: 2, deleted: 0))

        source.stop()
        let last = published.content
        try "1\n".write(toFile: POSIXPath.join(repository.path, "a.txt"), atomically: true, encoding: .utf8)
        app.repository(app.repositories[0].id)?.requestRefresh(.full, reason: .user)
        await app.idle()
        #expect(published.content == last)
    }

    private func channel(_ directory: String) -> MenuBarChannel {
        MenuBarChannel(directory: URL(filePath: directory, directoryHint: .isDirectory), name: "test.\(UUID().uuidString)")
    }

    @Test("content read in the other process is what was written, to a path's exact bytes")
    func content() throws {
        let directory = try createTempDirectory()
        var written = MenuBarContent()
        written.inProgress = MenuBarContent.Section((1...7).map { index in
            MenuBarContent.Row(
                repositoryID: RepositoryID(),
                path: "/work/cafe\u{301}-\(index)",
                title: "work",
                owner: nil,
                branch: MenuBarContent.Branch(name: "main", isDetached: false),
                status: index == 1 ? .changing(WorkLineCounts(added: 1, deleted: 2)) : .other(.waitingOnChecks, title: "Waiting on checks")
            )
        })
        channel(directory).write(written)
        let read = try #require(channel(directory).readContent())
        #expect(read == written)
        #expect(read.inProgress.rows.map(\.id) == written.inProgress.rows.map(\.id))
        #expect(read.inProgress.rows.count == MenuBarContent.rowLimit)
        #expect(read.inProgress.more == 2)
    }

    @Test("a request is taken once, and not long after it was made")
    func request() throws {
        let directory = try createTempDirectory()
        let request = MenuBarRequest.open(RepositoryID(), path: "/work")
        let now = Date()
        channel(directory).leave(request, now: now)
        #expect(channel(directory).takeRequest(now: now.addingTimeInterval(5)) == request)
        #expect(channel(directory).takeRequest(now: now.addingTimeInterval(5)) == nil)
        channel(directory).leave(.showHome, now: now)
        #expect(channel(directory).takeRequest(now: now.addingTimeInterval(3600)) == nil)
    }
}
