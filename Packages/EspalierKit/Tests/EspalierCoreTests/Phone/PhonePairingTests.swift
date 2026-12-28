// Pairing an iPhone and unpairing it, from either side, over a relay in
// memory: what's kept, what the relay forgets, and what runs meanwhile.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import EspalierSupport
import Foundation
import Testing
import TestSupport

@Suite("iPhone pairing", .offline, .hangGuard(minutes: 5)) @MainActor
struct PhonePairingTests {
    @Test("a code pairs an iPhone: its channel is open before it's welcomed, the pairing is kept, and the code's channel goes")
    func pairs() async throws {
        let fixture = try await PhoneFixture.make()
        let app = fixture.app
        let code = try await fixture.showCode()
        let codeChannel = try #require(PairingCode(url: code)).channel
        var wasOpen = false
        let phone = try #require(try await TestPhone.pair(with: code, relay: fixture.relay, now: fixture.scheduler.now) { pairing in
            wasOpen = fixture.relay.hasChannel(pairing.channel)
        })
        #expect(wasOpen)
        await waitUntilObserved { app.phone.pairing == .paired(name: "iPhone") }
        #expect(app.phone.phones.map(\.name) == ["iPhone"])
        #expect(app.phone.isPaired)
        #expect(fixture.power.isRunning)

        await phone.connect()
        try await phone.send(.appeared)
        await waitUntilObserved { !phone.boards.isEmpty }
        #expect(app.phone.phones.map(\.status) == [.connected])
        await waitUntil { !fixture.relay.hasChannel(codeChannel) }

        // The next launch has it.
        await app.prepareForTermination()
        let relaunched = await fixture.harness.loadedApp()
        #expect(relaunched.phone.phones.map(\.id) == [phone.pairing.channel])
        await relaunched.prepareForTermination()
    }

    @Test("when the pairing's channel can't be opened, the iPhone isn't welcomed and nothing is kept")
    func channelRefused() async throws {
        let fixture = try await PhoneFixture.make()
        let code = try await fixture.showCode()
        fixture.relay.setRefusesNewChannels(true)
        let answer = Task { try await TestPhone.pair(with: code, relay: fixture.relay, now: fixture.scheduler.now) }
        await waitUntilObserved { fixture.app.phone.pairing == .finishing }
        await fixture.scheduler.waitForSleep(of: .seconds(20))
        await fixture.scheduler.advance(by: .seconds(20))
        await waitUntilObserved { fixture.app.phone.pairing == .failed }
        #expect(try await answer.value == nil)
        #expect(fixture.app.phone.phones.isEmpty)
        #expect(fixture.harness.defaults.defaults.stringArray(forKey: PreferenceKey.pairedPhones) ?? [] == [])
    }

    @Test("canceling once an iPhone has answered undoes the pairing")
    func canceledWhileFinishing() async throws {
        let fixture = try await PhoneFixture.make()
        let code = try await fixture.showCode()
        fixture.relay.setRefusesNewChannels(true)
        let answer = Task { try await TestPhone.pair(with: code, relay: fixture.relay, now: fixture.scheduler.now) }
        await waitUntilObserved { fixture.app.phone.pairing == .finishing }
        fixture.app.phone.cancelPairing()
        fixture.relay.setRefusesNewChannels(false)
        #expect(try await answer.value == nil)
        #expect(!fixture.app.phone.isPaired)
        #expect(fixture.harness.defaults.defaults.stringArray(forKey: PreferenceKey.pairedPhones) ?? [] == [])
        await waitUntil { fixture.relay.channelCount == 0 }
    }

    @Test("a code stops working when it expires, and when the user cancels", arguments: [true, false])
    func codeEnds(expires: Bool) async throws {
        let fixture = try await PhoneFixture.make()
        let code = try await fixture.showCode()
        let channel = try #require(PairingCode(url: code)).channel
        if expires {
            await fixture.scheduler.advance(by: .seconds(PairingInvitation.lifetime))
            await waitUntilObserved { fixture.app.phone.pairing == .expired }
        } else {
            fixture.app.phone.cancelPairing()
            #expect(fixture.app.phone.pairing == nil)
        }
        await waitUntil { !fixture.relay.hasChannel(channel) }
        #expect(try await TestPhone.pair(with: code, relay: fixture.relay, now: fixture.scheduler.now) == nil)
        #expect(!fixture.app.phone.isPaired)
    }

    @Test("without a relay nothing can be paired, and without a pairing nothing runs")
    func nothingPaired() async throws {
        let harness = try AppHarness()
        let app = await harness.loadedApp()
        #expect(!app.phone.isAvailable)
        app.phone.startPairing()
        #expect(app.phone.pairing == nil)

        let fixture = try await PhoneFixture.make()
        #expect(fixture.app.phone.isAvailable)
        #expect(!fixture.app.phone.feed.isRunning)
        #expect(!fixture.power.isRunning)
        #expect(fixture.relay.channelCount == 0)
    }

    @Test("unpairing tells the iPhone, and leaves nothing here or at the relay")
    func unpairs() async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        await phone.connect()
        fixture.app.phone.unpair(phone.pairing.channel)
        #expect(fixture.app.phone.phones.isEmpty)
        #expect(!fixture.app.phone.feed.isRunning)
        #expect(!fixture.power.isRunning)
        await fixture.app.phone.idle()
        await waitUntilObserved { phone.refusal != nil }
        #expect(phone.messages.last == .unpaired)
        #expect(phone.refusal == .closed)
        try expectNothingKept(fixture, phone.pairing)
    }

    @Test("an iPhone unpaired without a network is gone at once; the relay forgets it when it can be reached, even at another launch", arguments: [true, false])
    func unpairsOffline(relaunches: Bool) async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        await fixture.settle()
        #expect(fixture.relay.snapshot(phone.pairing.channel) != nil)
        fixture.relay.setReachable(false)
        await waitUntilObserved { fixture.app.phone.phones.first?.status == .macOffline }

        fixture.app.phone.unpair(phone.pairing.channel)
        #expect(!fixture.app.phone.isPaired)
        let secrets = fixture.harness.secrets
        let channel = phone.pairing.channel.description
        #expect(try secrets.secret(service: PhoneModel.secretService, account: channel) == nil)
        // What's kept closes the channel and can't read what's in it.
        let kept = try #require(try secrets.secret(service: PhoneClosings.secretService, account: channel))
        #expect(!kept.contains(phone.pairing.root.base64EncodedString()))

        var app = fixture.app
        if relaunches {
            let quitting = Task { await fixture.app.prepareForTermination() }
            await fixture.scheduler.waitForSleep(of: .seconds(2))
            await fixture.scheduler.advance(by: .seconds(2))
            await quitting.value
            #expect(try secrets.secret(service: PhoneClosings.secretService, account: channel) != nil)
            app = await fixture.harness.loadedApp()
        }
        #expect(!app.phone.isPaired)
        fixture.relay.setReachable(true)
        await app.phone.idle()
        try expectNothingKept(fixture, phone.pairing)
        await phone.connect()
        await waitUntilObserved { phone.refusal == .closed }
    }

    @Test("unpairing on the iPhone unpairs the Mac, now or when it's back, and it doesn't open the channel again", arguments: [true, false])
    func unpairedByPhone(whileMacIsAway: Bool) async throws {
        let fixture = try await PhoneFixture.make()
        let phone = try await fixture.pair()
        await phone.connect()
        if whileMacIsAway {
            await fixture.app.prepareForTermination()
            let link = fixture.relay.connect(RelayEndpoint(phone.pairing, side: .phone))
            await link.start()
            try await link.closeChannel()
            let app = await fixture.harness.loadedApp()
            await waitUntilObserved { !app.phone.isPaired }
            await app.phone.idle()
        } else {
            try await phone.send(.unpaired)
            await waitUntilObserved { !fixture.app.phone.isPaired }
            await fixture.app.phone.idle()
        }
        try expectNothingKept(fixture, phone.pairing)
    }

    /// Nothing of the pairing is in the Keychain, the settings, or at the
    /// relay.
    private func expectNothingKept(_ fixture: PhoneFixture, _ pairing: Pairing) throws {
        let channel = pairing.channel.description
        for service in [PhoneModel.secretService, PhoneClosings.secretService] {
            #expect(try fixture.harness.secrets.secret(service: service, account: channel) == nil)
        }
        for key in [PreferenceKey.pairedPhones, PreferenceKey.closingPhones] {
            #expect(fixture.harness.defaults.defaults.stringArray(forKey: key) ?? [] == [])
        }
        #expect(!fixture.relay.hasChannel(pairing.channel))
    }

    /// Waits for something that isn't observable, and that nothing holds up.
    private func waitUntil(_ condition: () -> Bool) async {
        while !condition(), !Task.isCancelled {
            await Task.yield()
        }
    }

    // MARK: What runs while one is paired

    @Test("while an iPhone is paired, the background services and the selected repository's watch go on with the app inactive and its window hidden")
    func keepsRunning() async throws {
        let fixture = try await PhoneFixture.make(backgroundServices: .branchPullRequests)
        let app = fixture.app
        let (repository, _) = try await setupRepositoryWithRemote()
        let model = try await fixture.harness.addAndSelect(repository, to: app)
        func pause() {
            app.setActive(false)
            app.setMainWindowVisible(false)
        }
        pause()
        #expect(app.background.indicators.isPaused)
        #expect(!app.background.branchPullRequests.isRunning)
        #expect(!model.wantsWatching)

        app.setActive(true)
        app.setMainWindowVisible(true)
        let phone = try await fixture.pair()
        pause()
        #expect(!app.background.indicators.isPaused)
        #expect(app.background.branchPullRequests.isRunning)
        #expect(model.wantsWatching)

        app.phone.unpair(phone.pairing.channel)
        #expect(app.background.indicators.isPaused)
        #expect(!app.background.branchPullRequests.isRunning)
        #expect(!model.wantsWatching)
        await app.phone.idle()
    }
}
