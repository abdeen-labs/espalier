// A relay in memory and an iPhone, for tests of what the Mac says to one.

import EspalierCore
import EspalierLink
import EspalierSupport
import Foundation
import Observation
import Synchronization
import Testing
import TestSupport

/// A relay in memory: channels as the real one keeps them, with the pushes
/// recorded.
public final class TestRelay: Sendable {
    private struct Channel {
        let token: String
        var links: [LinkSide: TestRelayLink] = [:]
        var snapshot: Data?
        var pushKinds: Set<PushKind> = []
        var alerts: [(sealed: Data, collapse: String)] = []
        var activities: [(event: ActivityEvent, sealed: Data)] = []
    }

    private struct State {
        var isReachable = true
        var refusesNewChannels = false
        var channels: [ChannelID: Channel] = [:]
        var closed: Set<ChannelID> = []
        var waiting: [TestRelayLink] = []
    }

    public static let url = URL(string: "https://relay.test")!

    private let state = Mutex(State())

    public init() {}

    public func connect(_ endpoint: RelayEndpoint) -> TestRelayLink {
        TestRelayLink(endpoint, relay: self)
    }

    /// Whether it answers. Turned off, connections drop; turned on, the ones
    /// that wait connect again.
    public func setReachable(_ isReachable: Bool) {
        let links = state.withLock { state -> [TestRelayLink] in
            state.isReachable = isReachable
            if isReachable {
                defer { state.waiting = [] }
                return state.waiting
            }
            let links = state.channels.values.flatMap(\.links.values)
            for id in state.channels.keys {
                state.channels[id]?.links = [:]
            }
            state.waiting += links
            return links
        }
        for link in links {
            if isReachable {
                attach(link)
            } else {
                link.yield(.disconnected)
            }
        }
    }

    /// Whether a Mac can open a channel that isn't there; the ones that
    /// wait open once they can.
    public func setRefusesNewChannels(_ refuses: Bool) {
        let links = state.withLock { state -> [TestRelayLink] in
            state.refusesNewChannels = refuses
            guard !refuses else {
                return []
            }
            defer { state.waiting = [] }
            return state.waiting
        }
        for link in links {
            attach(link)
        }
    }

    public func hasChannel(_ id: ChannelID) -> Bool {
        state.withLock { $0.channels[id] != nil }
    }

    public var channelCount: Int {
        state.withLock { $0.channels.count }
    }

    public func snapshot(_ id: ChannelID) -> Data? {
        state.withLock { $0.channels[id]?.snapshot }
    }

    public func alerts(_ id: ChannelID) -> [(sealed: Data, collapse: String)] {
        state.withLock { $0.channels[id]?.alerts ?? [] }
    }

    public func activities(_ id: ChannelID) -> [(event: ActivityEvent, sealed: Data)] {
        state.withLock { $0.channels[id]?.activities ?? [] }
    }

    /// Gives the relay the iPhone's push tokens, or takes them away.
    public func setPushKinds(_ kinds: Set<PushKind>, _ id: ChannelID) {
        let mac = state.withLock { state in
            state.channels[id]?.pushKinds = kinds
            return state.channels[id]?.links[.mac]
        }
        mac?.yield(.pushKinds(kinds))
    }

    // MARK: What links do

    fileprivate func attach(_ link: TestRelayLink) {
        let endpoint = link.endpoint
        enum Outcome {
            case waiting
            case refused(RelayRefusal)
            case connected(RelayStatus, snapshot: Data?, replaced: TestRelayLink?, peer: TestRelayLink?)
        }
        let outcome = state.withLock { state -> Outcome in
            guard state.isReachable else {
                state.waiting.append(link)
                return .waiting
            }
            if state.closed.contains(endpoint.channel) {
                return .refused(.closed)
            }
            if state.channels[endpoint.channel] == nil {
                guard endpoint.side == .mac else {
                    return .refused(.noChannel)
                }
                guard !state.refusesNewChannels else {
                    state.waiting.append(link)
                    return .waiting
                }
                state.channels[endpoint.channel] = Channel(token: endpoint.token)
            }
            guard var channel = state.channels[endpoint.channel], channel.token == endpoint.token else {
                return .refused(.unauthorized)
            }
            let replaced = channel.links.updateValue(link, forKey: endpoint.side)
            state.channels[endpoint.channel] = channel
            let peer = channel.links[endpoint.side.other]
            return .connected(
                RelayStatus(isPeerConnected: peer != nil, pushKinds: channel.pushKinds),
                snapshot: endpoint.side == .phone ? channel.snapshot : nil,
                replaced: replaced,
                peer: peer
            )
        }
        switch outcome {
        case .waiting:
            link.yield(.disconnected)
        case .refused(let refusal):
            link.refuse(refusal)
        case .connected(let status, let snapshot, let replaced, let peer):
            replaced?.refuse(.replaced)
            link.yield(.connected(status))
            if let snapshot {
                link.yield(.snapshot(snapshot))
            }
            peer?.yield(.peer(connected: true))
        }
    }

    fileprivate func detach(_ link: TestRelayLink) {
        let endpoint = link.endpoint
        let peer = state.withLock { state -> TestRelayLink? in
            state.waiting.removeAll { $0 === link }
            guard state.channels[endpoint.channel]?.links[endpoint.side] === link else {
                return nil
            }
            state.channels[endpoint.channel]?.links[endpoint.side] = nil
            return state.channels[endpoint.channel]?.links[endpoint.side.other]
        }
        peer?.yield(.peer(connected: false))
    }

    fileprivate func pass(_ frame: Data, from link: TestRelayLink) throws {
        try peer(of: link)?.yield(.frame(frame))
    }

    private func peer(of link: TestRelayLink) throws -> TestRelayLink? {
        try state.withLock { state in
            guard let channel = state.channels[link.endpoint.channel], channel.links[link.endpoint.side] === link else {
                throw LinkError.notConnected
            }
            return channel.links[link.endpoint.side.other]
        }
    }

    fileprivate func keep(_ sealed: Data, from link: TestRelayLink) throws {
        guard sealed.count <= RelayConnection.maximumSnapshotSize else {
            throw LinkError.tooLarge
        }
        _ = try peer(of: link)
        state.withLock { $0.channels[link.endpoint.channel]?.snapshot = sealed }
    }

    fileprivate func push(_ sealed: Data, collapse: String, from link: TestRelayLink) throws {
        _ = try peer(of: link)
        state.withLock { $0.channels[link.endpoint.channel]?.alerts.append((sealed, collapse)) }
    }

    fileprivate func push(_ event: ActivityEvent, _ sealed: Data, from link: TestRelayLink) throws {
        _ = try peer(of: link)
        state.withLock { $0.channels[link.endpoint.channel]?.activities.append((event, sealed)) }
    }

    fileprivate func close(from link: TestRelayLink) throws {
        _ = try peer(of: link)
        let links = state.withLock { state -> [TestRelayLink] in
            state.closed.insert(link.endpoint.channel)
            return state.channels.removeValue(forKey: link.endpoint.channel).map { Array($0.links.values) } ?? []
        }
        for link in links {
            link.refuse(.closed)
        }
    }
}

extension LinkSide {
    fileprivate var other: LinkSide {
        self == .mac ? .phone : .mac
    }
}

/// One side's connection to a `TestRelay`.
public final class TestRelayLink: RelayLink {
    public let events: AsyncStream<RelayEvent>
    fileprivate let endpoint: RelayEndpoint
    private let relay: TestRelay
    private let continuation: AsyncStream<RelayEvent>.Continuation

    fileprivate init(_ endpoint: RelayEndpoint, relay: TestRelay) {
        self.endpoint = endpoint
        self.relay = relay
        (events, continuation) = AsyncStream.makeStream()
    }

    fileprivate func yield(_ event: RelayEvent) {
        continuation.yield(event)
    }

    fileprivate func refuse(_ refusal: RelayRefusal) {
        continuation.yield(.refused(refusal))
        continuation.finish()
    }

    public func start() async {
        relay.attach(self)
    }

    public func stop() async {
        relay.detach(self)
        continuation.finish()
    }

    public func retryNow() async {}
    public func flush() async throws {}

    public func send(_ frame: Data) async throws {
        try relay.pass(frame, from: self)
    }

    public func keepSnapshot(_ sealed: Data) async throws {
        try relay.keep(sealed, from: self)
    }

    public func pushAlert(_ sealed: Data, collapse: String) async throws {
        try relay.push(sealed, collapse: collapse, from: self)
    }

    public func pushActivity(_ event: ActivityEvent, _ sealed: Data) async throws {
        try relay.push(event, sealed, from: self)
    }

    public func closeChannel() async throws {
        try relay.close(from: self)
    }
}

/// Sleep and waking, when the test says.
@MainActor
public final class ManualPowerMonitor: PowerMonitor {
    private var willSleep: (@MainActor () async -> Void)?
    private var didWake: (@MainActor () -> Void)?

    public init() {}

    public var isRunning: Bool {
        willSleep != nil
    }

    public func start(willSleep: @escaping @MainActor () async -> Void, didWake: @escaping @MainActor () -> Void) {
        self.willSleep = willSleep
        self.didWake = didWake
    }

    public func stop() {
        willSleep = nil
        didWake = nil
    }

    /// Returns once the Mac could sleep.
    public func sleep() async {
        await willSleep?()
    }

    public func wake() {
        didWake?()
    }
}

/// How long ago the user touched the Mac.
public final class TestInput: Sendable {
    private let interval = Mutex<TimeInterval>(0)

    public init() {}

    public var timeSince: TimeInterval {
        get { interval.withLock { $0 } }
        set { interval.withLock { $0 = newValue } }
    }
}

extension PhoneEnvironment {
    /// On `relay`, or on none.
    public static func test(
        _ relay: TestRelay?,
        presentation: any PhonePresentation = PlainPhonePresentation(),
        power: (any PowerMonitor)? = nil,
        input: TestInput = TestInput()
    ) -> PhoneEnvironment {
        let hub = relay ?? TestRelay()
        return PhoneEnvironment(
            relay: relay == nil ? nil : TestRelay.url,
            macName: { "MacBook Pro" },
            connect: { hub.connect($0) },
            presentation: presentation,
            power: power,
            timeSinceInput: { input.timeSince }
        )
    }
}

/// An iPhone: it pairs with a code, connects, and keeps what the Mac sends.
@MainActor @Observable
public final class TestPhone {
    public let pairing: Pairing
    /// What came on the connection, in order.
    public private(set) var messages: [MacMessage] = []
    public private(set) var snapshots: [LinkSnapshot] = []
    public private(set) var isMacConnected = false
    /// Why the relay ended the connection.
    public private(set) var refusal: RelayRefusal?

    @ObservationIgnored private let relay: TestRelay
    @ObservationIgnored private let cipher: LinkCipher
    @ObservationIgnored private var sender: LinkSender
    @ObservationIgnored private var receiver: LinkReceiver
    @ObservationIgnored private var link: TestRelayLink?

    public init(_ pairing: Pairing, relay: TestRelay) {
        self.pairing = pairing
        self.relay = relay
        cipher = LinkCipher(pairing, side: .phone)
        sender = LinkSender(cipher)
        receiver = LinkReceiver(cipher)
    }

    /// Pairs with the Mac that shows `code`. Returns once it's welcomed;
    /// nil when the Mac closes the code's channel first.
    ///
    /// - Parameter whenWelcomed: Runs as the welcome arrives.
    public static func pair(
        with code: URL,
        relay: TestRelay,
        now: Date,
        whenWelcomed: (Pairing) -> Void = { _ in }
    ) async throws -> TestPhone? {
        let answer = try PairingAnswer(to: try #require(PairingCode(url: code)), phoneName: "iPhone", now: now)
        let link = relay.connect(answer.endpoint)
        await link.start()
        for await event in link.events {
            switch event {
            case .connected:
                try await link.send(answer.hello)
            case .frame(let frame) where answer.isWelcome(frame):
                whenWelcomed(answer.pairing)
                await link.stop()
                return TestPhone(answer.pairing, relay: relay)
            default:
                continue
            }
        }
        return nil
    }

    /// Connects to the pairing's channel.
    public func connect() async {
        let link = relay.connect(RelayEndpoint(pairing, side: .phone))
        self.link = link
        refusal = nil
        Task { [weak self] in
            for await event in link.events {
                self?.receive(event)
            }
        }
        await link.start()
    }

    public func disconnect() async {
        await link?.stop()
        link = nil
    }

    private func receive(_ event: RelayEvent) {
        switch event {
        case .connected(let status):
            isMacConnected = status.isPeerConnected
        case .peer(let connected):
            isMacConnected = connected
        case .frame(let frame):
            do {
                if let message = try receiver.receive(MacMessage.self, frame) {
                    messages.append(message)
                }
            } catch {
                Issue.record("A frame the iPhone can't read: \(error)")
            }
        case .snapshot(let sealed):
            do {
                snapshots.append(try open(sealed))
            } catch {
                Issue.record("A snapshot the iPhone can't read: \(error)")
            }
        case .refused(let refusal):
            self.refusal = refusal
        case .disconnected, .pushKinds:
            break
        }
    }

    public func open(_ sealed: Data) throws -> LinkSnapshot {
        try cipher.open(LinkSnapshot.self, sealed, as: .snapshot)
    }

    /// The snapshot the relay keeps now.
    public func keptSnapshot() throws -> LinkSnapshot? {
        try relay.snapshot(pairing.channel).map(open)
    }

    public func alerts() throws -> [AlertContent] {
        try relay.alerts(pairing.channel).map { try cipher.open(AlertContent.self, $0.sealed, as: .push) }
    }

    public func activities() throws -> [(event: ActivityEvent, content: ActivityContent)] {
        try relay.activities(pairing.channel).map { ($0.event, try cipher.open(ActivityContent.self, $0.sealed, as: .push)) }
    }

    public func send(_ message: PhoneMessage) async throws {
        for frame in try sender.frames(for: message) {
            try await link?.send(frame)
        }
    }

    /// Asks, and waits for the answer.
    public func ask(_ request: PhoneRequest) async throws -> LinkReply {
        let id = LinkRequestID()
        try await send(.request(id, request))
        await waitUntilObserved { self.reply(to: id) != nil }
        return try #require(reply(to: id))
    }

    private func reply(to id: LinkRequestID) -> LinkReply? {
        for case .reply(id, let reply) in messages {
            return reply
        }
        return nil
    }

    /// The boards that came, in order.
    public var boards: [Board] {
        messages.compactMap { if case .board(let board) = $0 { board } else { nil } }
    }

    /// The details of the work on screen that came, in order.
    public var details: [WorkDetail] {
        messages.compactMap { if case .work(let detail) = $0 { detail } else { nil } }
    }
}
