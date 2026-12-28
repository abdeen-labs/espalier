// Pairing, unpairing, and what's left on the iPhone after each.

#if DEBUG
import EspalierLink
import EspalierPhoneData
import Foundation
import TestSupport
import Testing

@testable import EspalierPhone

@MainActor
@Suite(.hangGuard(minutes: 5))
struct PhoneModelTests {
    /// The app in front, paired and showing the Mac's board.
    private func paired(_ phone: PhoneHarness) async -> PhoneModel {
        phone.mac.board = phone.board(at: 10)
        let model = PhoneModel(services: phone.services)
        model.setActive(true)
        await waitUntilObserved { model.link?.board != nil }
        await model.settle()
        return model
    }

    // MARK: Pairing

    @Test func scanningACodePairs() async throws {
        let phone = try PhoneHarness(isPaired: false)
        phone.mac.board = phone.board(at: 10)
        let model = PhoneModel(services: phone.services)
        model.push.readPermission = { .undecided }
        #expect(model.link == nil)
        model.setActive(true)
        model.scanned(phone.mac.code)
        await waitUntilObserved { model.link?.board != nil && model.question != nil }
        #expect(model.link?.pairing.root == phone.mac.pairing?.root)
        #expect(phone.pairings.load()?.root == phone.mac.pairing?.root)
        #expect(model.pairing.state == .ready)
        // Notifications are asked about now, and not before.
        #expect(model.question == .notifications)
        // The code's channel was let go.
        #expect(phone.mac.connections.map(\.endpoint.channel) == [phone.mac.pairing?.channel])
    }

    @Test(arguments: [
        NamedCase("the code was used, or is too old", (LoopbackMac.Presence.refused(.noChannel), PairingFailure.codeExpired)),
        NamedCase("the Mac isn't there", (.away(since: nil), .noAnswer)),
        NamedCase("the relay can't be reached", (.unreachable, .noConnection)),
    ])
    func whyPairingFails(_ example: NamedCase<(LoopbackMac.Presence, PairingFailure)>) async throws {
        let phone = try PhoneHarness(isPaired: false)
        phone.mac.presence = example.value.0
        let model = PhoneModel(services: phone.services)
        model.setActive(true)
        model.pair(with: phone.mac.code)
        if example.value.1 != .codeExpired {
            await phone.sleeps.finish(PairingModel.timeout)
        }
        await waitUntilObserved { model.pairing.state == .failed(example.value.1, macName: "Studio") }
        #expect(model.link == nil)
        #expect(phone.pairings.load() == nil)
        model.pairing.reset()
        #expect(model.pairing.state == .ready)
    }

    @Test func aCodeFromOutsideTheAppAsksFirst() throws {
        let phone = try PhoneHarness(isPaired: false)
        let model = PhoneModel(services: phone.services)
        model.open(phone.mac.code.url)
        #expect(model.question == .pair(phone.mac.code, replacing: nil))
        #expect(model.pairing.state == .ready)
        model.open(try #require(URL(string: "espalier://pair#nonsense")))
        #expect(model.question == .badLink)
    }

    @Test func aCodeScannedWhilePairedAsksFirst() async throws {
        let phone = try PhoneHarness()
        let model = await paired(phone)
        let other = phone.anotherMac("Laptop")
        model.scanned(other.code)
        #expect(model.question == .pair(other.code, replacing: "Studio"))
        #expect(model.link?.pairing.root == phone.mac.pairing?.root)
    }

    // MARK: Unpairing

    @Test func unpairingDeletesEverythingBeforeTheRelayAnswers() async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        let model = await paired(phone)
        let link = try #require(model.link)
        #expect(phone.exists(phone.folder(pairing)))
        #expect(phone.shared.summary() != nil)
        #expect(phone.shared.pushKey() != nil)
        var ended = 0
        model.onUnpaired = { ended += 1 }

        phone.mac.hangsOnClose = true
        model.end(.byUser)
        #expect(model.link == nil)
        #expect(phone.pairings.load() == nil)
        #expect(phone.shared.summary() == nil)
        #expect(phone.shared.pushKey() == nil)
        #expect(ended == 1)
        // The goodbye is out, and the relay says nothing.
        await waitUntilObserved { phone.sleeps.count(ChannelCloser.timeout) == 1 }
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(phone.pairings.closings() == [ChannelClosing(pairing)])

        // What the Mac still says, or the app still does, leaves nothing.
        phone.mac.say(.board(phone.board(at: 20)))
        link.setViewed(true, work: PhoneHarness.harbor, file: FileID(rawValue: "a"), contentID: "1")
        // Its time is up; the next try works.
        phone.mac.hangsOnClose = false
        await phone.sleeps.finish(ChannelCloser.timeout)
        await model.settle()
        await link.settle()
        #expect(link.board == nil)
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(phone.shared.summary() == nil)
        #expect(phone.shared.pushKey() == nil)
        #expect(phone.mac.closed == [pairing.channel])
        #expect(phone.pairings.closings().isEmpty)
    }

    @Test func unpairingTellsTheMac() async throws {
        let phone = try PhoneHarness()
        let model = await paired(phone)
        model.end(.byUser)
        await model.settle()
        #expect(phone.mac.received.last == .unpaired)
        #expect(phone.mac.closed.count == 1)
        #expect(phone.pairings.closings().isEmpty)
        #expect(phone.mac.connections.isEmpty)
    }

    @Test(arguments: [
        NamedCase("open still", LoopbackMac.Presence.away(since: nil)),
        NamedCase("closed by now", .refused(.closed)),
        NamedCase("forgotten by the relay", .refused(.noChannel)),
    ])
    func aChannelLeftOfflineIsClosedLater(_ later: NamedCase<LoopbackMac.Presence>) async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        let model = await paired(phone)
        phone.hasNetwork = false
        phone.mac.become(.unreachable)
        await waitUntilObserved { model.link?.status == .offline }
        model.end(.byUser)
        await phone.sleeps.finish(ChannelCloser.timeout)
        await model.settle()
        #expect(phone.pairings.load() == nil)
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(phone.pairings.closings() == [ChannelClosing(pairing)])

        let opened = phone.mac.openCount
        phone.mac.presence = later.value
        phone.hasNetwork = true
        await phone.heard { phone.mac.openCount > opened }
        await model.settle()
        #expect(phone.pairings.closings().isEmpty)
    }

    /// What's kept to close a channel can't open what was sent through it.
    @Test func aClosingHasNoRootKey() throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        let encoder = JSONEncoder()
        encoder.outputFormatting = .withoutEscapingSlashes
        let root = pairing.root.base64EncodedString()
        #expect(String(decoding: try encoder.encode(pairing), as: UTF8.self).contains(root))
        #expect(!String(decoding: try encoder.encode(ChannelClosing(pairing)), as: UTF8.self).contains(root))
    }

    @Test func theMacUnpairing() async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        let model = await paired(phone)
        model.path = [.work(PhoneHarness.harbor)]
        phone.mac.say(.unpaired)
        await waitUntilObserved { model.link == nil }
        await model.settle()
        #expect(model.endedMacName == "Studio")
        #expect(model.path.isEmpty)
        #expect(phone.pairings.load() == nil)
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(phone.shared.summary() == nil)
        #expect(phone.shared.pushKey() == nil)
        #expect(phone.pairings.closings().isEmpty)
    }

    // MARK: Replacing

    @Test func pairingWithAnotherMacDeletesTheFirstOnes() async throws {
        let phone = try PhoneHarness()
        let first = try #require(phone.mac.pairing)
        let model = await paired(phone)
        var ended = 0
        model.onUnpaired = { ended += 1 }
        let other = phone.anotherMac("Laptop")
        other.board = phone.board(at: 5)
        // The first one's goodbye takes until after the second is there.
        phone.mac.hangsOnClose = true
        model.pair(with: other.code)
        await waitUntilObserved { model.link?.pairing.channel == other.pairing?.channel && model.link?.board != nil }
        await model.link?.settle()
        let second = try #require(other.pairing)
        #expect(ended == 1)
        #expect(!phone.exists(phone.folder(first)))
        #expect(phone.exists(phone.folder(second)))
        #expect(phone.shared.summary()?.macName == "Laptop")
        #expect(phone.shared.pushKey() == PushKey(second))

        phone.mac.hangsOnClose = false
        await phone.sleeps.finish(ChannelCloser.timeout)
        await model.settle()
        #expect(phone.mac.closed == [first.channel])
        #expect(phone.pairings.closings().isEmpty)
        #expect(phone.pairings.load()?.root == second.root)
        #expect(model.link?.board == other.board)
        #expect(phone.exists(phone.folder(second)))
        #expect(phone.shared.summary()?.macName == "Laptop")
        #expect(phone.shared.pushKey() == PushKey(second))
    }

    // MARK: Opening the app

    @Test func leftoversOfAnUnpairingCutShortAreDeleted() async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        _ = await paired(phone)
        phone.pairings.remove()
        let model = PhoneModel(services: phone.services)
        #expect(model.link == nil)
        #expect(!phone.exists(phone.folder(pairing)))
        #expect(phone.shared.summary() == nil)
        #expect(phone.shared.pushKey() == nil)
    }

    /// Before the first unlock the Keychain says nothing about a pairing.
    @Test func aLockedKeychainDeletesNothing() async throws {
        let phone = try PhoneHarness()
        let pairing = try #require(phone.mac.pairing)
        await paired(phone).setActive(false)
        phone.pairings.isLocked = true
        let model = PhoneModel(services: phone.services)
        #expect(model.link == nil)
        #expect(phone.exists(phone.folder(pairing)))
        #expect(phone.shared.summary() != nil)
        #expect(phone.shared.pushKey() != nil)

        phone.pairings.isLocked = false
        phone.mac.presence = .away(since: nil)
        model.setActive(true)
        await waitUntilObserved { model.link?.board != nil }
        #expect(model.link?.pairing.root == pairing.root)
    }

    // MARK: Push tokens and places

    @Test func pushTokensReachTheRelayInFrontAndInTheBackground() async throws {
        let phone = try PhoneHarness()
        let model = await paired(phone)
        model.push.setToken(Data([1]), for: .activityStart)
        await phone.heard { phone.mac.tokens.contains { $0.token == "01" } }

        model.setActive(false)
        var work: Task<Void, Never>?
        model.runInBackground = { run in work = Task { await run() } }
        model.push.setToken(Data([2]), for: .activity)
        await phone.sleeps.finish(.seconds(2))
        await work?.value
        #expect(phone.mac.tokens.contains { $0.kind == .activity && $0.token == "02" })
        #expect(phone.mac.connections.isEmpty)
    }

    @Test func aTokenThatIsNotKnownYetLeavesTheRelaysAlone() async throws {
        let phone = try PhoneHarness()
        let model = await paired(phone)
        #expect(!phone.mac.tokens.contains { $0.kind == .activity })
        model.push.setToken(nil, for: .activity)
        await phone.heard { phone.mac.tokens.contains { $0.kind == .activity && $0.token == nil } }
    }

    @Test func theMacHearsWhichWorkIsOpen() async throws {
        let phone = try PhoneHarness()
        let model = await paired(phone)
        let work = PhoneHarness.harbor
        model.open(WorkLink.url(for: work))
        #expect(model.path == [.work(work)])
        model.path.append(.reader(work, commit: nil, file: nil))
        model.path.append(.settings)
        model.path = []
        await phone.heard { phone.mac.received.last == .focused(nil) }
        #expect(phone.mac.received.suffix(2) == [.focused(work), .focused(nil)])
    }
}
#endif
