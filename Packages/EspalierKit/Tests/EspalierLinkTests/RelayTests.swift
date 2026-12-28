import Foundation
import TestSupport
import Testing
@testable import EspalierLink

/// The relay to test against: `ESPALIER_RELAY_URL`, such as
/// `http://localhost:8080` for one started with `bun run dev` in `relay/`.
private let relay = ProcessInfo.processInfo.environment["ESPALIER_RELAY_URL"].flatMap(URL.init(string:))

/// One side's connection, and what happens on it.
private struct RelayClient {
    let connection: RelayConnection
    private var events: AsyncStream<RelayEvent>.Iterator

    init(_ endpoint: RelayEndpoint) async {
        connection = RelayConnection(endpoint)
        events = connection.events.makeAsyncIterator()
        await connection.start()
    }

    /// What happens next, or nil once the connection is over.
    mutating func next() async -> RelayEvent? {
        await events.next()
    }

    /// The next event, which has to be the connection.
    mutating func connected() async throws -> RelayStatus {
        guard case .connected(let status) = await next() else {
            throw NotConnected()
        }
        return status
    }

    struct NotConnected: Error {}
}

@Suite("Relay", .enabled(if: relay != nil, "runs when ESPALIER_RELAY_URL names a relay"))
struct RelayTests {
    /// Pairs over the relay as the apps do, and connects both sides to the
    /// pairing's own channel.
    private func pair() async throws -> (mac: RelayClient, phone: RelayClient, macPairing: Pairing, phonePairing: Pairing) {
        var invitation = PairingInvitation(relay: try #require(relay), macName: "Mac", now: .now)
        var macOnCode = await RelayClient(invitation.endpoint)
        #expect(try await macOnCode.connected() == RelayStatus(isPeerConnected: false))

        let answer = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: .now)
        var phoneOnCode = await RelayClient(answer.endpoint)
        #expect(try await phoneOnCode.connected().isPeerConnected)
        #expect(await macOnCode.next() == .peer(connected: true))
        try await phoneOnCode.connection.send(answer.hello)
        guard case .frame(let hello) = await macOnCode.next() else {
            throw RelayClient.NotConnected()
        }

        let (macPairing, welcome) = try invitation.accept(hello, now: .now)
        var mac = await RelayClient(RelayEndpoint(macPairing, side: .mac))
        #expect(try await !mac.connected().isPeerConnected)
        try await macOnCode.connection.send(welcome)
        try await macOnCode.connection.closeChannel()

        // The welcome comes before the news that the channel closed.
        #expect(await phoneOnCode.next() == .frame(welcome))
        #expect(answer.isWelcome(welcome))
        #expect(await phoneOnCode.next() == .refused(.closed))
        #expect(await macOnCode.next() == .refused(.closed))

        var phone = await RelayClient(RelayEndpoint(answer.pairing, side: .phone))
        #expect(try await phone.connected().isPeerConnected)
        #expect(await mac.next() == .peer(connected: true))
        return (mac, phone, macPairing, answer.pairing)
    }

    private func stop(_ clients: RelayClient...) async {
        for client in clients {
            await client.connection.stop()
        }
    }

    @Test("pairing moves to the pairing's own channel, and a long message goes each way", .hangGuard(minutes: 5))
    func messages() async throws {
        var (mac, phone, macPairing, phonePairing) = try await pair()
        let board = MacMessage.work(WorkDetail(
            id: WorkID(rawValue: "w"), asOf: Date(timeIntervalSince1970: 5), baseName: "main",
            commits: [CommitSummary(
                sha: "a", summary: "s", body: randomBytes(6_000_000).base64EncodedString(), authorName: "n",
                date: Date(timeIntervalSince1970: 4), isLocal: true
            )],
            commitCount: 1, files: [], hasUncommittedChanges: false
        ))
        var macSender = LinkSender(LinkCipher(macPairing, side: .mac))
        let frames = try macSender.frames(for: board)
        for frame in frames {
            try await mac.connection.send(frame)
        }
        var phoneReceiver = LinkReceiver(LinkCipher(phonePairing, side: .phone))
        var received: MacMessage?
        for _ in frames {
            guard case .frame(let frame) = await phone.next() else {
                throw RelayClient.NotConnected()
            }
            received = try phoneReceiver.receive(MacMessage.self, frame)
        }
        #expect(received == board)

        var phoneSender = LinkSender(LinkCipher(phonePairing, side: .phone))
        let appeared = try phoneSender.frames(for: PhoneMessage.appeared)[0]
        try await phone.connection.send(appeared)
        #expect(await mac.next() == .frame(appeared))
        await stop(mac, phone)
    }

    @Test("the largest snapshot waits for the iPhone", .hangGuard(minutes: 5))
    func snapshot() async throws {
        var (mac, phone, _, phonePairing) = try await pair()
        let snapshot = randomBytes(RelayConnection.maximumSnapshotSize)
        try await mac.connection.keepSnapshot(randomBytes(100))
        try await mac.connection.keepSnapshot(snapshot)
        // Once this is through, the relay has what came before it.
        try await mac.connection.send(Data([1]))
        #expect(await phone.next() == .frame(Data([1])))
        await phone.connection.stop()
        #expect(await mac.next() == .peer(connected: false))
        await mac.connection.stop()

        phone = await RelayClient(RelayEndpoint(phonePairing, side: .phone))
        _ = try await phone.connected()
        #expect(await phone.next() == .snapshot(snapshot))
        await stop(phone)
    }

    @Test("a connection the relay won't have says why, and ends", .hangGuard(minutes: 5))
    func refusals() async throws {
        var (mac, phone, macPairing, _) = try await pair()
        let endpoint = RelayEndpoint(macPairing, side: .phone)

        var stranger = await RelayClient(RelayEndpoint(relay: endpoint.relay, channel: endpoint.channel, token: "wrong", side: .phone))
        #expect(await stranger.next() == .refused(.unauthorized))
        #expect(await stranger.next() == nil)

        var early = await RelayClient(RelayEndpoint(relay: endpoint.relay, channel: ChannelID(), token: endpoint.token, side: .phone))
        #expect(await early.next() == .refused(.noChannel))

        var newPhone = await RelayClient(endpoint)
        _ = try await newPhone.connected()
        #expect(await phone.next() == .refused(.replaced))
        #expect(await mac.next() == .peer(connected: true))

        // The Mac is away when the iPhone unpairs, and learns of it later.
        await mac.connection.stop()
        #expect(await newPhone.next() == .peer(connected: false))
        try await newPhone.connection.closeChannel()
        #expect(await newPhone.next() == .refused(.closed))
        mac = await RelayClient(RelayEndpoint(macPairing, side: .mac))
        #expect(await mac.next() == .refused(.closed))
    }
}
