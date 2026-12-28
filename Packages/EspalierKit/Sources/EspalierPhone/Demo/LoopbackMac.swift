// A Mac and its relay in this process, for the demo mode and the tests: it
// pairs from a code of its own, seals what it says as the Mac does, and
// answers what it's asked from what it's been given.

#if DEBUG
import EspalierLink
import EspalierPhoneData
import Foundation

final class LoopbackMac {
    /// What a connection to the relay finds.
    enum Presence: Equatable {
        case here
        /// The relay is there, and the Mac isn't.
        case away(since: Date?)
        /// The relay can't be reached.
        case unreachable
        case refused(RelayRefusal)
    }

    /// A commit it can be asked for.
    struct Commit {
        var summary: CommitSummary
        var files: [WorkFile]
    }

    let name: String
    private var invitation: PairingInvitation
    private(set) var pairing: Pairing?
    private var sender: LinkSender?
    private var receiver: LinkReceiver?
    private(set) var connections: [LoopbackConnection] = []
    private var commits: [String: Commit] = [:]

    var presence: Presence
    var board: Board?
    var details: [WorkID: WorkDetail] = [:]
    var snapshot: LinkSnapshot?
    /// The content of a file's diff, in a piece of work or a commit.
    var diff: (WorkFile) -> FileDiff.Content? = { _ in nil }
    /// Whether it answers what it's asked.
    var isAnswering = true
    var closesChannels = true
    /// Whether closing a channel gets no answer from the relay, either way.
    var hangsOnClose = false

    private(set) var received: [PhoneMessage] = []
    private(set) var tokens: [PushToken] = []
    private(set) var closed: [ChannelID] = []
    /// How many times a connection reached for the relay.
    private(set) var openCount = 0
    /// Called after each message from the iPhone, and each connection.
    var onEvent: () -> Void = {}

    init(name: String = "MacBook Pro", now: Date, presence: Presence = .here) {
        self.name = name
        self.presence = presence
        invitation = PairingInvitation(relay: URL(string: "https://relay.example")!, macName: name, now: now)
    }

    var code: PairingCode { invitation.code }

    /// Pairs without a connection.
    func pair(phoneName: String = "iPhone", now: Date) throws -> Pairing {
        let answer = try PairingAnswer(to: code, phoneName: phoneName, now: now)
        try accept(answer.hello, now: now)
        return answer.pairing
    }

    @discardableResult
    private func accept(_ hello: Data, now: Date) throws -> Data {
        let (pairing, welcome) = try invitation.accept(hello, now: now)
        self.pairing = pairing
        return welcome
    }

    func connect(_ endpoint: RelayEndpoint) -> LoopbackConnection {
        LoopbackConnection(endpoint, mac: self)
    }

    func set(_ commit: Commit) {
        commits[commit.summary.sha] = commit
    }

    // MARK: The relay

    fileprivate func opened(_ connection: LoopbackConnection) {
        openCount += 1
        switch presence {
        case .unreachable:
            connection.yield(.disconnected)
            connections.append(connection)
        case .refused(let refusal):
            connection.finish(refusal)
        case .here, .away:
            guard !closed.contains(connection.endpoint.channel) else {
                return connection.finish(.closed)
            }
            connections.append(connection)
            if connection.endpoint.channel == pairing?.channel, let pairing {
                let cipher = LinkCipher(pairing, side: .mac)
                sender = LinkSender(cipher)
                receiver = LinkReceiver(cipher)
                connection.yield(.connected(status))
                if let snapshot, let sealed = try? cipher.seal(snapshot, as: .snapshot) {
                    connection.yield(.snapshot(sealed))
                }
            } else {
                connection.yield(.connected(status))
            }
        }
        onEvent()
    }

    private var status: RelayStatus {
        if case .away(let since) = presence {
            RelayStatus(isPeerConnected: false, peerLastSeen: since)
        } else {
            RelayStatus(isPeerConnected: true)
        }
    }

    /// Changes what connections find, and tells those there are.
    func become(_ presence: Presence) {
        self.presence = presence
        for connection in connections {
            switch presence {
            case .here:
                connection.yield(.connected(status))
            case .away:
                connection.yield(.peer(connected: false))
            case .unreachable:
                connection.yield(.disconnected)
            case .refused(let refusal):
                connection.finish(refusal)
            }
        }
    }

    fileprivate func stopped(_ connection: LoopbackConnection) {
        connections.removeAll { $0 === connection }
    }

    fileprivate func closeChannel(_ connection: LoopbackConnection) -> Bool {
        guard closesChannels, presence != .unreachable else {
            return false
        }
        closed.append(connection.endpoint.channel)
        connection.finish(.closed)
        onEvent()
        return true
    }

    fileprivate func register(_ token: PushToken) {
        tokens.append(token)
        onEvent()
    }

    // MARK: The Mac

    fileprivate func received(_ frame: Data, on connection: LoopbackConnection) {
        guard presence == .here else {
            return
        }
        if connection.endpoint.channel == invitation.code.channel {
            if let welcome = try? accept(frame, now: invitation.expires.addingTimeInterval(-60)) {
                connection.yield(.frame(welcome))
            }
            return
        }
        guard let message = try? receiver?.receive(PhoneMessage.self, frame) else {
            return
        }
        received.append(message)
        answer(message)
        onEvent()
    }

    private func answer(_ message: PhoneMessage) {
        guard isAnswering else {
            return
        }
        switch message {
        case .appeared:
            if let board {
                say(.board(board))
            }
        case .request(let id, let request):
            say(.reply(id, reply(to: request)))
        case .setViewed(let work, let file, let contentID, let isViewed):
            guard let index = details[work]?.files.firstIndex(where: { $0.id == file && $0.contentID == contentID }) else {
                return
            }
            details[work]?.files[index].mark = isViewed ? .viewed : .notViewed
            if let detail = details[work] {
                say(.work(detail))
            }
        case .focused, .unpaired:
            break
        }
    }

    private func reply(to request: PhoneRequest) -> LinkReply {
        switch request {
        case .work(let work):
            return details[work].map(LinkReply.work) ?? .failed(.notFound)
        case .diff(let work, let file):
            return reply(details[work]?.files.first { $0.id == file })
        case .commit(_, let sha):
            return commits[sha].map { .commit($0.summary, files: $0.files) } ?? .failed(.notFound)
        case .commitDiff(_, let sha, let file):
            return reply(commits[sha]?.files.first { $0.id == file })
        }
    }

    private func reply(_ file: WorkFile?) -> LinkReply {
        guard let file, let content = diff(file) else {
            return .failed(.notFound)
        }
        return .diff(FileDiff(file: file.id, contentID: file.contentID, content: content))
    }

    /// Says something to the iPhone, on every connection it has.
    func say(_ message: MacMessage) {
        for frame in (try? sender?.frames(for: message)) ?? [] {
            for connection in connections where connection.endpoint.channel == pairing?.channel {
                connection.yield(.frame(frame))
            }
        }
    }
}

/// A connection to a `LoopbackMac`.
nonisolated final class LoopbackConnection: LinkConnection {
    let events: AsyncStream<RelayEvent>
    let endpoint: RelayEndpoint
    private let continuation: AsyncStream<RelayEvent>.Continuation
    private let mac: LoopbackMac
    /// Ends once the connection stops.
    private let life = AsyncStream<Never>.makeStream()

    init(_ endpoint: RelayEndpoint, mac: LoopbackMac) {
        self.endpoint = endpoint
        self.mac = mac
        (events, continuation) = AsyncStream.makeStream()
    }

    func yield(_ event: RelayEvent) {
        continuation.yield(event)
    }

    func finish(_ refusal: RelayRefusal) {
        continuation.yield(.refused(refusal))
        continuation.finish()
    }

    func start() async {
        await mac.opened(self)
    }

    func stop() async {
        life.continuation.finish()
        continuation.finish()
        await mac.stopped(self)
    }

    func retryNow() async {
        await mac.opened(self)
    }

    func send(_ frame: Data) async throws {
        await mac.received(frame, on: self)
    }

    func register(_ token: PushToken) async throws {
        await mac.register(token)
    }

    func closeChannel() async throws {
        if await mac.hangsOnClose {
            for await _ in life.stream {}
            throw LinkError.notConnected
        }
        guard await mac.closeChannel(self) else {
            throw LinkError.notConnected
        }
    }
}

/// Keeps a pairing in memory.
nonisolated final class MemoryPairingStore: PairingStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var pairing: Pairing?
    private var left: [ChannelClosing] = []

    init(_ pairing: Pairing? = nil) {
        self.pairing = pairing
    }

    /// Whether it can be read, as the Keychain can't before the first
    /// unlock.
    var isLocked = false

    func find() throws -> Pairing? {
        try lock.withLock {
            guard !isLocked else {
                throw KeychainPairingStore.Failure(status: errSecInteractionNotAllowed)
            }
            return pairing
        }
    }

    func save(_ pairing: Pairing) throws {
        lock.withLock { self.pairing = pairing }
    }

    func remove() {
        lock.withLock { pairing = nil }
    }

    func closings() -> [ChannelClosing] {
        lock.withLock { left }
    }

    func setClosings(_ closings: [ChannelClosing]) {
        lock.withLock { left = closings }
    }
}
#endif
