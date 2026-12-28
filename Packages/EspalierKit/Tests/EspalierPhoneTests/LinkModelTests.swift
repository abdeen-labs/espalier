// The link to the Mac: its states, what's asked and how it fails, and what
// the iPhone keeps.

#if DEBUG
import EspalierLink
import EspalierPhoneData
import Foundation
import TestSupport
import Testing

@testable import EspalierPhone

@MainActor
@Suite(.hangGuard(minutes: 5))
struct LinkModelTests {
    private let harbor = PhoneHarness.harbor
    private let tides = PhoneHarness.tides

    // MARK: States

    @Test func connectsAndAsksForTheBoard() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        #expect(link.status == .live)
        #expect(link.board == phone.mac.board)
        #expect(!link.isAway)
    }

    @Test func aMacThatIsNotThereIsAwaySinceTheRelaySawIt() async throws {
        let phone = try PhoneHarness()
        phone.mac.presence = .away(since: PhoneHarness.time(5))
        let link = try phone.link()
        link.connect()
        await waitUntilObserved { link.status != .connecting }
        #expect(link.status == .away(LinkAbsence(since: PhoneHarness.time(5), reason: nil)))
        // It comes back.
        phone.mac.board = phone.board(at: 10)
        phone.mac.become(.here)
        await waitUntilObserved { link.board != nil }
        #expect(link.status == .live)
    }

    @Test func aMacThatSaysItLeavesIsAwayAtOnce() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        phone.mac.say(.leaving(.asleep))
        await waitUntilObserved { link.status != .live }
        #expect(link.status == .away(LinkAbsence(since: phone.now, reason: .asleep)))
        #expect(link.isAway)
    }

    /// The reason is kept, so opening the app later still says it.
    @Test func whyTheMacLeftIsKnownTheNextTime() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        phone.mac.say(.leaving(.quit))
        await waitUntilObserved { link.status != .live }
        await link.settle()
        link.disconnect()

        let left = phone.now.addingTimeInterval(1)
        phone.mac.presence = .away(since: left)
        let next = try phone.link()
        next.connect()
        await waitUntilObserved { next.status == .away(LinkAbsence(since: left, reason: .quit)) }
        #expect(next.isAway)
    }

    @Test func aShortGapIsNotAnAbsence() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        let grace = LinkModel.peerGracePeriod
        phone.mac.become(.away(since: nil))
        await waitUntilObserved { phone.sleeps.count(grace) == 1 }
        #expect(link.status == .live)
        phone.mac.become(.here)
        await waitUntilObserved { phone.sleeps.count(grace) == 0 }
        #expect(link.status == .live)

        phone.mac.become(.away(since: nil))
        await phone.sleeps.finish(grace)
        await waitUntilObserved { link.status != .live }
        #expect(link.status == .away(LinkAbsence(since: phone.now, reason: nil)))
    }

    @Test func aRelayThatNeverAnswersIsOutOfReach() async throws {
        let phone = try PhoneHarness()
        phone.mac.presence = .unreachable
        let link = try phone.link()
        link.connect()
        await phone.heard { !phone.mac.connections.isEmpty }
        for _ in 1..<LinkModel.failureLimit {
            #expect(link.status == .connecting)
            phone.mac.become(.unreachable)
        }
        await waitUntilObserved { link.status == .unreachable }
        phone.mac.presence = .here
        phone.mac.board = phone.board(at: 10)
        link.retry()
        await waitUntilObserved { link.board != nil }
        #expect(link.status == .live)
    }

    @Test func withoutANetworkItIsOfflineAndConnectsOnceThereIsOne() async throws {
        let phone = try PhoneHarness()
        phone.hasNetwork = false
        phone.mac.presence = .unreachable
        phone.mac.board = phone.board(at: 10)
        let link = try phone.link()
        link.connect()
        await waitUntilObserved { link.status == .offline }
        phone.mac.presence = .here
        phone.hasNetwork = true
        await waitUntilObserved { link.board != nil }
        #expect(link.status == .live)
    }

    @Test(arguments: [
        NamedCase("no channel", (RelayRefusal.noChannel, true)),
        NamedCase("closed", (.closed, true)),
        NamedCase("unauthorized", (.unauthorized, true)),
        NamedCase("replaced by another connection", (.replaced, false)),
    ])
    func refusalsThatEndThePairing(_ refusal: NamedCase<(RelayRefusal, Bool)>) async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        var hasEnded = false
        link.onEnd = { hasEnded = true }
        phone.mac.isAnswering = false
        let asking = Task { try await link.refresh(harbor) }
        await phone.heard { phone.requestCount == 1 }
        phone.mac.become(.refused(refusal.value.0))
        // What's out fails as the refusal is handled.
        await #expect(throws: LinkRequestFailure.notConnected) { try await asking.value }
        #expect(hasEnded == refusal.value.1)
    }

    // MARK: Asking

    @Test func theSameQuestionIsAskedOnce() async throws {
        let phone = try PhoneHarness()
        phone.mac.details[harbor] = phone.detail(at: 11, [PhoneHarness.file("a.swift")])
        let link = try await phone.liveLink()
        async let first: Void = link.refresh(harbor)
        async let second: Void = link.refresh(harbor)
        _ = try await (first, second)
        #expect(link.details[harbor] == phone.mac.details[harbor])
        #expect(phone.requestCount == 1)
    }

    @Test func aQuestionWithNoAnswerIsAskedOnceMore() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        phone.mac.isAnswering = false
        let asking = Task { try await link.refresh(harbor) }
        await phone.sleeps.finish(LinkModel.replyTimeout)
        await phone.heard { phone.requestCount == 2 }
        await phone.sleeps.finish(LinkModel.replyTimeout)
        await #expect(throws: LinkRequestFailure.timedOut) { try await asking.value }
        #expect(phone.requestCount == 2)
    }

    @Test func whatIsAskedFailsWhenTheMacLeaves() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        phone.mac.isAnswering = false
        let asking = Task { try await link.refresh(harbor) }
        await phone.heard { phone.requestCount == 1 }
        phone.mac.say(.leaving(.asleep))
        await #expect(throws: LinkRequestFailure.notConnected) { try await asking.value }
        // And nothing's sent to a Mac that's away.
        await #expect(throws: LinkRequestFailure.notConnected) { try await link.refresh(harbor) }
        #expect(phone.requestCount == 1)
    }

    /// A notification's tap opens its work before the app has connected
    /// again.
    @Test func whatIsAskedBeforeTheAppIsBackDoesNotHoldUpTheNext() async throws {
        let phone = try PhoneHarness()
        phone.mac.details[harbor] = phone.detail(at: 11, [PhoneHarness.file("a.swift")])
        let link = try await phone.liveLink()
        let count = link.liveCount
        link.disconnect()
        await #expect(throws: LinkRequestFailure.notConnected) { try await link.refresh(harbor) }
        link.connect()
        await #expect(throws: LinkRequestFailure.notConnected) { try await link.refresh(harbor) }
        await waitUntilObserved { link.liveCount > count }
        try await link.refresh(harbor)
        #expect(link.details[harbor] == phone.mac.details[harbor])
    }

    @Test func workThatIsGoneIsNotFound() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        await #expect(throws: LinkRequestFailure.notFound) { try await link.refresh(harbor) }
    }

    @Test func theMacHearsWhatIsOnScreenAgainWhenItComesBack() async throws {
        let phone = try PhoneHarness()
        let link = try await phone.liveLink()
        link.focus(harbor)
        await phone.heard { phone.mac.received.contains(.focused(harbor)) }
        let heard = phone.mac.received.count
        let live = link.liveCount
        phone.mac.say(.leaving(.asleep))
        await waitUntilObserved { link.status != .live }
        phone.mac.become(.here)
        await phone.heard { phone.mac.received.count == heard + 2 }
        #expect(phone.mac.received.suffix(2) == [.appeared, .focused(harbor)])
        #expect(link.liveCount == live + 1)
    }

    // MARK: Out of date

    @Test func anOlderBoardOrDetailIsIgnored() async throws {
        let phone = try PhoneHarness()
        phone.mac.details[harbor] = phone.detail(at: 20, [PhoneHarness.file("new.swift")])
        phone.mac.board = phone.board(at: 20)
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        phone.mac.say(.board(phone.board(at: 15, [])))
        phone.mac.say(.work(phone.detail(at: 15, [])))
        // Messages are taken in order, so once this is here they were.
        phone.mac.say(.work(phone.detail(at: 16, [], id: tides)))
        await waitUntilObserved { link.details[tides] != nil }
        #expect(link.board == phone.mac.board)
        #expect(link.details[harbor] == phone.mac.details[harbor])
    }

    @Test func aBoardOlderThanTheOneOnDiskIsIgnored() async throws {
        let phone = try PhoneHarness()
        let newest = phone.board(at: 20)
        phone.mac.board = newest
        let link = try await phone.liveLink()
        await link.settle()
        link.disconnect()

        phone.mac.board = phone.board(at: 15, [])
        phone.mac.snapshot = LinkSnapshot(board: phone.board(at: 12, []))
        phone.mac.details[tides] = phone.detail(at: 21, [], id: tides)
        let next = try phone.link()
        next.connect()
        await waitUntilObserved { next.status == .live }
        // Its answer comes after the board.
        try await next.refresh(tides)
        #expect(next.board == newest)
    }

    @Test func aSnapshotShowsWhatTheMacLeft() async throws {
        let phone = try PhoneHarness()
        let file = PhoneHarness.file("a.swift")
        let diff = FileDiff(file: file.id, contentID: file.contentID, content: .binary)
        phone.mac.presence = .away(since: PhoneHarness.time(20))
        phone.mac.snapshot = LinkSnapshot(
            board: phone.board(at: 20), details: [phone.detail(at: 20, [file])],
            diffs: [SnapshotDiff(work: harbor, diff: diff)], absence: .asleep
        )
        let link = try phone.link()
        link.connect()
        await waitUntilObserved { link.status == .away(LinkAbsence(since: PhoneHarness.time(20), reason: .asleep)) }
        await link.settle()
        #expect(link.board == phone.mac.snapshot?.board)
        #expect(try await link.diff(harbor, file) == diff)
    }

    // MARK: Kept on disk

    @Test func whatWasReadOpensWithoutTheMac() async throws {
        let phone = try PhoneHarness()
        let file = PhoneHarness.file("a.swift")
        let commit = CommitSummary(sha: "c0ffee", summary: "Draw", body: "", authorName: "Mara", date: PhoneHarness.start, isLocal: true)
        phone.mac.details[harbor] = phone.detail(at: 11, [file])
        phone.mac.diff = { _ in .tooLarge }
        phone.mac.set(.init(summary: commit, files: [file]))
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        let diff = try await link.diff(harbor, file)
        let files = try await link.commit(harbor, sha: commit.sha)
        let commitDiff = try await link.commitDiff(harbor, sha: commit.sha, file)
        await link.settle()
        link.disconnect()

        let next = try phone.link()
        await next.open()
        #expect(next.board == phone.mac.board)
        #expect(next.details == [harbor: phone.detail(at: 11, [file])])
        #expect(try await next.diff(harbor, file) == diff)
        #expect(try await next.commit(harbor, sha: commit.sha) == files)
        #expect(try await next.commitDiff(harbor, sha: commit.sha, file) == commitDiff)
        // Another version of the file was never read.
        await #expect(throws: LinkRequestFailure.notConnected) {
            try await next.diff(harbor, PhoneHarness.file("a.swift", content: "2"))
        }
    }

    @Test func workThatLeavesTheBoardIsForgotten() async throws {
        let phone = try PhoneHarness()
        phone.mac.details[harbor] = phone.detail(at: 11, [])
        phone.mac.details[tides] = phone.detail(at: 11, [], id: tides)
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        try await link.refresh(tides)
        phone.mac.say(.board(phone.board(at: 12, [tides])))
        await waitUntilObserved { link.board?.work.count == 1 }
        #expect(Array(link.details.keys) == [tides])
        await link.settle()
        let next = try phone.link()
        await next.open()
        #expect(Array(next.details.keys) == [tides])
    }

    @Test func aClosedCacheKeepsNothing() async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        let cache = LinkCache(root: phone.cache, channel: pairing.channel)
        await cache.save(phone.board(at: 1))
        #expect(phone.exists(phone.folder(pairing)))
        await cache.close()
        #expect(!phone.exists(phone.folder(pairing)))
        await cache.save(phone.board(at: 2))
        await cache.save(phone.detail(at: 2, []))
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(await cache.open() == CachedLink())
    }

    // MARK: Viewed marks

    private func mark(_ link: LinkModel, _ file: WorkFile) -> ViewedMark? {
        link.files(harbor).first { $0.id == file.id }?.mark
    }

    @Test func aMarkShowsAtOnceAndReachesTheMac() async throws {
        let phone = try PhoneHarness()
        let file = PhoneHarness.file("a.swift", mark: .changedSince)
        phone.mac.details[harbor] = phone.detail(at: 11, [file])
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        link.setViewed(true, work: harbor, file: file.id, contentID: file.contentID)
        #expect(mark(link, file) == .viewed)
        await waitUntilObserved { link.details[harbor]?.files.first?.mark == .viewed }
        #expect(phone.mac.received.contains(.setViewed(work: harbor, file: file.id, contentID: "1", viewed: true)))
    }

    @Test func aMarkMadeAwayIsSentOnceTheMacIsBackEvenAfterARestart() async throws {
        let phone = try PhoneHarness()
        let file = PhoneHarness.file("a.swift")
        phone.mac.details[harbor] = phone.detail(at: 11, [file])
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        phone.mac.say(.leaving(.asleep))
        await waitUntilObserved { link.status != .live }
        link.setViewed(true, work: harbor, file: file.id, contentID: file.contentID)
        #expect(mark(link, file) == .viewed)
        await link.settle()
        link.disconnect()

        let next = try phone.link()
        await next.open()
        #expect(mark(next, file) == .viewed)
        next.connect()
        await waitUntilObserved { next.details[harbor]?.files.first?.mark == .viewed }
        // The Mac has it, so it's not sent again.
        let sent = phone.mac.received.count
        let live = next.liveCount
        phone.mac.become(.here)
        await waitUntilObserved { next.liveCount > live }
        await next.settle()
        #expect(phone.mac.received.dropFirst(sent) == [.appeared])
    }

    @Test func aMarkIsMootOnceTheFileChanges() async throws {
        let phone = try PhoneHarness()
        let file = PhoneHarness.file("a.swift")
        phone.mac.details[harbor] = phone.detail(at: 11, [file])
        let link = try await phone.liveLink()
        try await link.refresh(harbor)
        phone.mac.isAnswering = false
        link.setViewed(true, work: harbor, file: file.id, contentID: file.contentID)
        let changed = PhoneHarness.file("a.swift", content: "2", mark: .changedSince)
        phone.mac.say(.work(phone.detail(at: 12, [changed])))
        await waitUntilObserved { link.details[harbor]?.asOf == PhoneHarness.time(12) }
        #expect(mark(link, file) == .changedSince)
    }

    // MARK: The unseen dot

    private func isUnseen(_ link: LinkModel, _ work: WorkID) throws -> Bool {
        link.isUnseen(try #require(link.card(work)))
    }

    @Test func workIsUnseenUntilItIsOpened() async throws {
        let phone = try PhoneHarness()
        // Active after the pairing, and before it.
        phone.mac.board = Board(
            asOf: PhoneHarness.time(10), work: [phone.card(harbor, .changingNow, activity: 9), phone.card(tides, .filesChanged, activity: -5)], quietRepositoryCount: 0
        )
        let link = try await phone.liveLink()
        #expect(try isUnseen(link, harbor))
        #expect(try !isUnseen(link, tides))
        #expect(link.overview?.unseenCount == 1)
        link.focus(harbor)
        #expect(try !isUnseen(link, harbor))

        // What changes while it's open is seen; what does after isn't.
        phone.mac.say(.board(phone.board(at: 12)))
        await waitUntilObserved { link.board?.asOf == PhoneHarness.time(12) }
        #expect(try !isUnseen(link, harbor))
        #expect(try isUnseen(link, tides))
        link.focus(nil)
        await link.settle()
        let next = try phone.link()
        await next.open()
        #expect(try !isUnseen(next, harbor))
        phone.mac.say(.board(phone.board(at: 13)))
        await waitUntilObserved { link.board?.asOf == PhoneHarness.time(13) }
        #expect(try isUnseen(link, harbor))
    }
}
#endif
