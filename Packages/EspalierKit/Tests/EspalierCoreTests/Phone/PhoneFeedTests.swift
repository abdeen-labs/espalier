// What reaches a paired iPhone, and when: the board and the work on its
// screen while its app is open, snapshots while it isn't, answers, viewed
// marks, notifications, and the Live Activity. On a manual clock.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import Testing
import TestSupport

@Suite("iPhone feed", .offline, .hangGuard(minutes: 5)) @MainActor
struct PhoneFeedTests {
    // MARK: Live

    @Test("an open iPhone gets the board as Home has it, and again as it changes, with the totals of the work since its base")
    func board() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        await phone.connect()
        try await phone.send(.appeared)
        let (_, worktree) = try await fixture.addWork { worktree in
            try write("a.txt", "1\n2\n", in: worktree)
        }
        let id = try fixture.workID(worktree.path)
        let first = try #require(phone.boards.last)
        #expect(first.work.map(\.id) == (fixture.app.board.needsYou + fixture.app.board.inProgress).map { phoneWorkID($0.id) })
        let card = try #require(first.work.first { $0.id == id })
        #expect(card.head?.name == "agent/nav")
        #expect(card.changes == ChangeCounts(files: 1, additions: 2, deletions: 0))
        #expect(card.recentFiles.map(\.name) == ["a.txt"])

        try write("b.txt", "1\n", in: worktree)
        try await fixture.changed(POSIXPath.join(worktree.path, "b.txt"))
        #expect(phone.boards.last?.work.first { $0.id == id }?.changes == ChangeCounts(files: 2, additions: 3, deletions: 0))
        #expect(phone.boards.map(\.asOf) == phone.boards.map(\.asOf).sorted())
    }

    @Test("changes close together go out together")
    func coalesces() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (_, worktree) = try await fixture.addWork()
        await phone.connect()
        try await phone.send(.appeared)
        await fixture.settle()
        let count = phone.boards.count
        for index in 0..<5 {
            fixture.app.phone.feed.setNeedsUpdate()
            try write("\(index).txt", "1\n", in: worktree)
        }
        try await fixture.changed(POSIXPath.join(worktree.path, "0.txt"))
        // At most the change, and its totals once they've loaded.
        #expect((1...2).contains(phone.boards.count - count))
    }

    @Test("the work on the iPhone's screen comes again when it changes, and other work doesn't")
    func focused() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (repository, worktree) = try await fixture.addWork { try write("a.txt", "1\n", in: $0) }
        await phone.connect()
        try await phone.send(.appeared)
        try await phone.send(.focused(fixture.workID(worktree.path)))
        await fixture.settle()
        #expect(phone.details.last?.files.map(\.path) == ["a.txt"])

        let count = phone.details.count
        try write("main.txt", "1\n", in: repository)
        try await fixture.changed(POSIXPath.join(repository.path, "main.txt"))
        #expect(phone.details.count == count)

        try write("b.txt", "1\n", in: worktree)
        try await fixture.changed(POSIXPath.join(worktree.path, "b.txt"))
        #expect(phone.details.last?.files.map(\.path) == ["a.txt", "b.txt"])
    }

    // MARK: Questions

    @Test("answers for work, diffs, and commits it listed, and nothing else: an ID or a commit it didn't offer isn't found")
    func answers() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (_, worktree) = try await fixture.addWork { worktree in
            try write("a.txt", "1\n", in: worktree)
            try await runGit(["add", "a.txt"], worktree)
            try await runGit(["commit", "-q", "-m", "Add a"], worktree)
        }
        let id = try fixture.workID(worktree.path)
        await phone.connect()
        guard case .work(let detail) = try await phone.ask(.work(id)) else {
            Issue.record("No detail")
            return
        }
        let file = try #require(detail.files.first)
        let commit = try #require(detail.commits.first)
        guard case .diff(let diff) = try await phone.ask(.diff(id, file.id)) else {
            Issue.record("No diff")
            return
        }
        #expect(diff.contentID == file.contentID)
        guard case .commit(commit, let files) = try await phone.ask(.commit(id, sha: commit.sha)),
              case .diff = try await phone.ask(.commitDiff(id, sha: commit.sha, try #require(files.first).id))
        else {
            Issue.record("No commit")
            return
        }

        // The base's commit is in the repository, but isn't the work's.
        let base = JSCompat.trim(try await runGit(["rev-parse", "main"], worktree))
        let unknown: [PhoneRequest] = [
            .work(WorkID(rawValue: "/etc")),
            .diff(WorkID(rawValue: worktree.path), file.id),
            .diff(id, FileID(rawValue: "../../../etc/passwd")),
            .diff(id, FileID(rawValue: "a.txt")),
            .commit(id, sha: base),
            .commit(id, sha: "HEAD"),
            .commit(id, sha: "--output=/tmp/x"),
            .commitDiff(id, sha: commit.sha, FileID(rawValue: "a.txt")),
        ]
        for request in unknown {
            #expect(try await phone.ask(request) == .failed(.notFound), "\(request)")
        }
    }

    // MARK: Viewed marks

    @Test("marking a file viewed on the iPhone marks it on the Mac, in All Work too, unless the file has changed since")
    func viewedMarks() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (local, _) = try await setupRepositoryWithRemote()
        try await runGit(["checkout", "-q", "-b", "feature"], local)
        try write("a.txt", "1\n", in: local)
        try await runGit(["add", "a.txt"], local)
        try await runGit(["commit", "-q", "-m", "Add a"], local)
        let model = try await fixture.harness.addAndSelect(local, to: fixture.app)
        model.allWork.choose(.allWork)
        await fixture.settle()
        let id = try fixture.workID(model.record.path)
        await phone.connect()
        try await phone.send(.appeared)
        try await phone.send(.focused(id))
        await fixture.settle()
        let file = try #require(phone.details.last?.files.first)
        #expect(file.mark == .notViewed)
        func isViewedOnMac() -> Bool {
            model.allWork.files.first.map(model.allWork.isViewed) == true
        }

        try await phone.send(.setViewed(work: id, file: file.id, contentID: file.contentID, viewed: true))
        await fixture.settle()
        #expect(isViewedOnMac())
        #expect(phone.details.last?.files.first?.mark == .viewed)

        try await phone.send(.setViewed(work: id, file: file.id, contentID: file.contentID, viewed: false))
        await fixture.settle()
        #expect(!isViewedOnMac())

        // The file changes, and the iPhone hasn't seen it yet.
        try write("a.txt", "2\n", in: local)
        let marks = fixture.app.viewedMarks.changes
        try await phone.send(.setViewed(work: id, file: file.id, contentID: file.contentID, viewed: true))
        try await phone.send(.setViewed(work: id, file: FileID(rawValue: "a.txt"), contentID: file.contentID, viewed: true))
        await fixture.settle()
        #expect(fixture.app.viewedMarks.changes == marks)
    }

    // MARK: Snapshots

    @Test("an iPhone that isn't there has a snapshot at the relay, made again no more than once a minute and only when something changed")
    func snapshots() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (_, worktree) = try await fixture.addWork { try write("a.txt", "1\n", in: $0) }
        await fixture.scheduler.advance(by: PhoneFeed.snapshotInterval)
        await fixture.settle()
        let id = try fixture.workID(worktree.path)
        let first = try #require(try phone.keptSnapshot())
        #expect(first.absence == nil)
        #expect(first.details.map(\.id).contains(id))
        #expect(first.diffs.map(\.work) == [id])

        await fixture.scheduler.advance(by: PhoneFeed.snapshotInterval)
        await fixture.settle()
        #expect(try phone.keptSnapshot()?.board.asOf == first.board.asOf)

        try write("b.txt", "1\n", in: worktree)
        try await fixture.changed(POSIXPath.join(worktree.path, "b.txt"))
        await fixture.scheduler.advance(by: PhoneFeed.snapshotInterval)
        await fixture.settle()
        #expect(try phone.keptSnapshot()?.diffs.count == 2)
    }

    @Test("a snapshot fits the relay whatever the work holds: the diffs that don't fit stay out")
    func snapshotSize() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        // Files that don't compress, 200 KB each.
        _ = try await fixture.addWork { worktree in
            for index in 0..<16 {
                var generator = SystemRandomNumberGenerator()
                let lines = (0..<4000).map { _ in String(generator.next(), radix: 36) + String(generator.next(), radix: 36) + String(generator.next(), radix: 36) }
                try write("\(index).txt", lines.joined(separator: "\n"), in: worktree)
            }
        }
        await fixture.scheduler.advance(by: PhoneFeed.snapshotInterval)
        await fixture.settle()
        let sealed = try #require(fixture.relay.snapshot(phone.pairing.channel))
        #expect(sealed.count <= RelayConnection.maximumSnapshotSize)
        let snapshot = try phone.open(sealed)
        #expect(snapshot.details.contains { $0.files.count == 16 })
        #expect((1..<16).contains(snapshot.diffs.count))
    }

    @Test("going to sleep tells the iPhone and leaves a last snapshot; waking brings the board back, never dated earlier")
    func sleep() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        let (_, worktree) = try await fixture.addWork { try write("a.txt", "1\n", in: $0) }
        await phone.connect()
        try await phone.send(.appeared)
        await fixture.settle()
        #expect(phone.isMacConnected)

        await fixture.power.sleep()
        await waitUntilObserved { !phone.isMacConnected }
        #expect(phone.messages.last == .leaving(.asleep))
        let snapshot = try #require(try phone.keptSnapshot())
        #expect(snapshot.absence == .asleep)
        #expect(snapshot.diffs.map(\.work) == [try fixture.workID(worktree.path)])

        let count = phone.boards.count
        fixture.power.wake()
        await waitUntilObserved { phone.isMacConnected }
        try await phone.send(.appeared)
        await fixture.settle()
        #expect(phone.boards.count > count)
        #expect(try #require(phone.boards.last).asOf >= snapshot.board.asOf)
        // The next time the iPhone goes, it isn't told that the Mac sleeps.
        await phone.disconnect()
        await fixture.settle()
        await fixture.scheduler.advance(by: PhoneFeed.snapshotInterval)
        await fixture.settle()
        #expect(try phone.keptSnapshot()?.absence == nil)
    }

    @Test("quitting leaves a last snapshot, and with the relay out of reach it doesn't wait for it")
    func quit() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        await fixture.settle()
        await fixture.app.prepareForTermination()
        #expect(try phone.keptSnapshot()?.absence == .quit)

        let app = await fixture.harness.loadedApp()
        fixture.relay.setReachable(false)
        await app.prepareForTermination()
    }

    @Test("handing over to another process leaves the iPhone its channel and its Live Activity, which that one goes on with")
    func handOver() async throws {
        let (fixture, phone, worktree) = try await started()
        fixture.relay.setPushKinds([.activityStart, .activity], phone.pairing.channel)
        await fixture.settle()
        await fixture.app.prepareForTermination(handsOver: true)
        #expect(try phone.keptSnapshot()?.absence == nil)
        #expect(try phone.activities().allSatisfy { $0.event != .end })

        let next = PhoneFixture(relay: fixture.relay, harness: fixture.harness, app: await fixture.harness.loadedApp(), power: fixture.power, input: fixture.input)
        next.app.setActive(false)
        await next.settle()
        #expect(next.app.phone.phones.map(\.name) == fixture.app.phone.phones.map(\.name))
        try await edit("a.txt", "9\n", in: worktree, next)
        #expect(try phone.activities().filter { $0.event == .start }.count == 1)
        await next.app.prepareForTermination()
        #expect(try phone.keptSnapshot()?.absence == .quit)
    }

    // MARK: Notifications

    /// Pairs an iPhone the relay can push to, whose user is away from the
    /// Mac.
    private func away(_ kinds: Set<PushKind>) async throws -> (PhoneFixture, TestPhone) {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        fixture.relay.setPushKinds(kinds, phone.pairing.channel)
        fixture.app.setActive(false)
        return (fixture, phone)
    }

    /// Changes a file, so its worktree is changing now.
    private func edit(_ path: String, _ contents: String, in worktree: Repository, _ fixture: PhoneFixture) async throws {
        try write(path, contents, in: worktree)
        try await fixture.changed(POSIXPath.join(worktree.path, path))
    }

    /// Ten minutes and more without a change.
    private func waitForQuiet(_ fixture: PhoneFixture) async {
        await fixture.settle()
        await fixture.scheduler.advance(by: .seconds(PieceOfWork.changingNowInterval + 1))
        await fixture.settle()
    }

    @Test("notifies once when work that was changing goes quiet, and again after it has changed again")
    func goneQuiet() async throws {
        let (fixture, phone) = try await away([.alert])
        let (_, worktree) = try await fixture.addWork()
        try await edit("a.txt", "1\n", in: worktree, fixture)
        #expect(try phone.alerts().isEmpty)
        await waitForQuiet(fixture)
        #expect(try phone.alerts().map(\.work) == [try fixture.workID(worktree.path)])
        await waitForQuiet(fixture)
        #expect(try phone.alerts().count == 1)
        try await edit("a.txt", "2\n", in: worktree, fixture)
        await waitForQuiet(fixture)
        #expect(try phone.alerts().count == 2)
    }

    @Test("says nothing while the user is using Espalier, and does once they've left the Mac with it in front")
    func userPresent() async throws {
        let (fixture, phone) = try await away([.alert])
        let (_, worktree) = try await fixture.addWork()
        fixture.app.setActive(true)
        try await edit("a.txt", "1\n", in: worktree, fixture)
        await waitForQuiet(fixture)
        #expect(try phone.alerts().isEmpty)
        fixture.input.timeSince = 60 * 60
        // Not for what happened while they were there.
        await waitForQuiet(fixture)
        #expect(try phone.alerts().isEmpty)
        try await edit("a.txt", "2\n", in: worktree, fixture)
        await waitForQuiet(fixture)
        #expect(try phone.alerts().count == 1)
    }

    @Test("sends no notification the settings turn off")
    func settingsOff() async throws {
        let (fixture, phone) = try await away([.alert, .activityStart])
        fixture.app.preferences.notifiesPhoneWhenQuiet = false
        fixture.app.preferences.showsPhoneLiveActivity = false
        let (_, worktree) = try await fixture.addWork()
        try await edit("a.txt", "1\n", in: worktree, fixture)
        await waitForQuiet(fixture)
        #expect(try phone.alerts().isEmpty)
        #expect(try phone.activities().isEmpty)
    }

    @Test("notifies once when a rebase stops on conflicts")
    func operationStopped() async throws {
        let (fixture, phone) = try await away([.alert])
        let (_, worktree) = try await fixture.addWork { worktree in
            try write("README.md", "Mine\n", in: worktree)
            try await runGit(["commit", "-q", "-am", "Mine"], worktree)
            try await runGit(["checkout", "-q", "-b", "other", "main"], worktree)
            try write("README.md", "Theirs\n", in: worktree)
            try await runGit(["commit", "-q", "-am", "Theirs"], worktree)
            try await runGit(["checkout", "-q", "agent/nav"], worktree)
        }
        _ = try await Dugite.exec(["rebase", "other"], worktree.path)
        try await fixture.changed(POSIXPath.join(worktree.path, "README.md"))
        #expect(try phone.alerts().map(\.work) == [try fixture.workID(worktree.path)])
        try await fixture.changed(POSIXPath.join(worktree.path, "README.md"))
        #expect(try phone.alerts().count == 1)
    }

    @Test("a Live Activity starts with the first change, updates no more often than Apple's budget lets it, and ends when nothing changes")
    func liveActivity() async throws {
        let (fixture, phone) = try await away([])
        let (_, worktree) = try await fixture.addWork()
        await waitForQuiet(fixture)
        fixture.relay.setPushKinds([.activityStart], phone.pairing.channel)
        await fixture.settle()
        #expect(try phone.activities().isEmpty)
        try await edit("a.txt", "1\n", in: worktree, fixture)
        #expect(try phone.activities().map(\.event) == [.start])
        #expect(try phone.activities().first?.content.rows.first?.changes?.additions == 1)
        // The iPhone has started it.
        fixture.relay.setPushKinds([.activityStart, .activity], phone.pairing.channel)
        for index in 0..<4 {
            try await edit("a.txt", String(repeating: "x\n", count: index + 2), in: worktree, fixture)
        }
        await fixture.scheduler.advance(by: PhoneNotifier.activityInterval)
        await fixture.settle()
        let updates = try phone.activities().dropFirst()
        #expect(updates.allSatisfy { $0.event == .update })
        #expect(updates.last?.content.rows.first?.changes?.additions == 5)
        let times = try phone.activities().map(\.content.asOf)
        #expect(zip(times, times.dropFirst()).allSatisfy { $1.timeIntervalSince($0) >= 20 })

        await waitForQuiet(fixture)
        #expect(try phone.activities().last?.event == .end)
        #expect(try phone.activities().count { $0.event == .end } == 1)
    }

    /// Pairs an iPhone with a Live Activity that was just started.
    private func started() async throws -> (PhoneFixture, TestPhone, Repository) {
        let (fixture, phone) = try await away([])
        let (_, worktree) = try await fixture.addWork()
        await waitForQuiet(fixture)
        fixture.relay.setPushKinds([.activityStart], phone.pairing.channel)
        try await edit("a.txt", "1\n", in: worktree, fixture)
        #expect(try phone.activities().map(\.event) == [.start])
        return (fixture, phone, worktree)
    }

    @Test("a Live Activity whose token never came may still be there: no other starts until the iPhone's app says it's gone")
    func activityWithoutToken() async throws {
        let (fixture, phone, worktree) = try await started()
        for index in 2..<4 {
            await waitForQuiet(fixture)
            try await edit("a.txt", "\(index)\n", in: worktree, fixture)
        }
        #expect(try phone.activities().map(\.event) == [.start])

        await phone.connect()
        try await phone.send(.appeared)
        await fixture.settle()
        // The user could have dismissed it: it waits for the next change.
        #expect(try phone.activities().map(\.event) == [.start])
        await waitForQuiet(fixture)
        try await edit("a.txt", "4\n", in: worktree, fixture)
        #expect(try phone.activities().map(\.event) == [.start, .start])
    }

    @Test("a Live Activity whose token never came is remembered after Espalier quits, for as long as iOS can show it")
    func activityWithoutTokenAcrossLaunches() async throws {
        let (fixture, phone, worktree) = try await started()
        await fixture.app.prepareForTermination()
        let next = PhoneFixture(relay: fixture.relay, harness: fixture.harness, app: await fixture.harness.loadedApp(), power: fixture.power, input: fixture.input)
        next.app.setActive(false)
        await waitForQuiet(next)
        try await edit("a.txt", "2\n", in: worktree, next)
        #expect(try phone.activities().map(\.event) == [.start])
        await next.scheduler.advance(by: .seconds(PhoneNotifier.activityLifetime))
        await waitForQuiet(next)
        try await edit("a.txt", "3\n", in: worktree, next)
        #expect(try phone.activities().map(\.event) == [.start, .start])
        await next.app.prepareForTermination()
    }

    @Test("another Live Activity starts only once the last has ended, which is asked for again when it hasn't")
    func activityAfterAnother() async throws {
        let (fixture, phone, worktree) = try await started()
        fixture.relay.setPushKinds([.activityStart, .activity], phone.pairing.channel)
        await waitForQuiet(fixture)
        #expect(try phone.activities().map(\.event) == [.start, .end])
        await fixture.scheduler.advance(by: PhoneNotifier.endRetryInterval)
        await fixture.settle()
        #expect(try phone.activities().map(\.event) == [.start, .end, .end])

        try await edit("a.txt", "2\n", in: worktree, fixture)
        #expect(try phone.activities().map(\.event) == [.start, .end, .end])
        fixture.relay.setPushKinds([.activityStart], phone.pairing.channel)
        await fixture.settle()
        #expect(try phone.activities().map(\.event) == [.start, .end, .end, .start])
    }

    @Test("a Live Activity the user dismissed stays away until something starts changing again")
    func dismissedActivity() async throws {
        let (fixture, phone, worktree) = try await started()
        fixture.relay.setPushKinds([.activityStart, .activity], phone.pairing.channel)
        await fixture.settle()
        fixture.relay.setPushKinds([.activityStart], phone.pairing.channel)
        try await edit("a.txt", "2\n", in: worktree, fixture)
        #expect(try phone.activities().count { $0.event == .start } == 1)
        await waitForQuiet(fixture)
        try await edit("a.txt", "3\n", in: worktree, fixture)
        #expect(try phone.activities().count { $0.event == .start } == 2)
    }
}
