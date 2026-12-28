// An app with an iPhone paired over a relay in memory, and repositories with
// work in them.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@MainActor
struct PhoneFixture {
    let relay: TestRelay
    let harness: AppHarness
    let app: AppModel
    let power: ManualPowerMonitor
    let input: TestInput

    var scheduler: ManualScheduler {
        harness.scheduler
    }

    static func make(backgroundServices: BackgroundServices = .workClock) async throws -> PhoneFixture {
        let relay = TestRelay()
        let power = ManualPowerMonitor()
        let input = TestInput()
        // From the real time, which git and the files' times go by.
        let harness = try AppHarness(
            scheduler: ManualScheduler(now: Date()),
            repositoryIndicators: true,
            backgroundServices: backgroundServices,
            phone: .test(relay, power: power, input: input)
        )
        return PhoneFixture(relay: relay, harness: harness, app: await harness.loadedApp(), power: power, input: input)
    }

    /// Shows a code, and waits for it.
    func showCode() async throws -> URL {
        app.phone.startPairing()
        await waitUntilObserved { if case .showingCode = app.phone.pairing { true } else { false } }
        guard case .showingCode(let url, _) = app.phone.pairing else {
            throw TestSupportError("No code shows")
        }
        return url
    }

    /// Pairs an iPhone, which isn't connected yet.
    func pair() async throws -> TestPhone {
        let phone = try await TestPhone.pair(with: showCode(), relay: relay, now: scheduler.now)
        await waitUntilObserved { if case .paired = app.phone.pairing { true } else { false } }
        app.phone.cancelPairing()
        return try #require(phone)
    }

    /// Lets what's running finish, and the time that short waits take pass.
    func settle() async {
        for _ in 0..<4 {
            await app.idle()
            await app.phone.idle()
            await scheduler.advance(by: .seconds(2))
        }
        await app.idle()
        await app.phone.idle()
    }

    /// The file at `path` changed at the clock's time: the file system
    /// reports it, and what follows ends.
    func changed(_ path: String) async throws {
        try FileManager.default.setAttributes([.modificationDate: scheduler.now], ofItemAtPath: path)
        harness.fileWatcher.emit(batch: [realPath(path)], flags: [.itemModified, .itemIsFile])
        // Git says the file isn't ignored; then the quiet period starts.
        await scheduler.waitForSleep(of: RepositoryIndicatorWatcher.configuration.quietPeriod)
        await settle()
    }

    /// Adds a repository with a commit on `main`, an `origin` it's pushed
    /// to, and a worktree on `agent/nav` beside it, while another repository
    /// is selected. Returns the repository and the worktree.
    func addWork(_ prepare: (Repository) async throws -> Void = { _ in }) async throws -> (repository: Repository, worktree: Repository) {
        let (local, _) = try await setupRepositoryWithRemote()
        let folder = POSIXPath.join(try createTempDirectory(prefix: "espalier-phone-"), "nav")
        try await runGit(["worktree", "add", "-q", "-b", "agent/nav", folder], local)
        let worktree = Repository(path: folder)
        try await prepare(worktree)
        let (other, _) = try await setupRepositoryWithRemote()
        _ = try await harness.addAndSelect(other, to: app)
        _ = try await app.addRepositories([local.path])
        await settle()
        return (local, worktree)
    }

    /// The ID the iPhone has for the work at `path`.
    func workID(_ path: String) throws -> WorkID {
        let piece = try #require(app.piecesOfWork.first { $0.path == path }, "No work at \(path)")
        return phoneWorkID(piece.id)
    }
}

func write(_ path: String, _ contents: String, in repository: Repository) throws {
    let fullPath = POSIXPath.join(repository.path, path)
    try FileManager.default.createDirectory(atPath: POSIXPath.dirname(fullPath), withIntermediateDirectories: true)
    try Data(contents.utf8).write(to: URL(exactFilePath: fullPath))
}
