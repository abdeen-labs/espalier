import EspalierLink
import EspalierSupport
import Foundation
import os

private let logger = Log.logger(category: "phone")

/// What `PhoneLink` tells of.
@MainActor
protocol PhoneLinkDelegate: AnyObject {
    /// The connection, or what's known of the iPhone, changed.
    func linkDidChange(_ link: PhoneLink)
    func link(_ link: PhoneLink, received message: PhoneMessage)
    /// The relay has no such channel any more: the iPhone unpaired.
    func linkDidEnd(_ link: PhoneLink)
}

/// The connection to one paired iPhone, through the relay.
///
/// What it sends goes out in the order it's asked, one thing at a time,
/// sealed off the main actor. A board or a detail still waiting when a
/// newer one comes gives way to it, so a slow connection gets the latest
/// and not every one between.
@MainActor
final class PhoneLink {
    /// How the connection to the relay is.
    enum Connection: Equatable {
        /// Not connected; it's trying.
        case connecting
        case connected
        /// The relay won't have it; it tries again when the Mac wakes.
        case refused
    }

    /// How long a notification is worth sending.
    private static let alertLifetime: TimeInterval = 15 * 60

    let pairing: Pairing
    weak var delegate: (any PhoneLinkDelegate)?

    private(set) var connection = Connection.connecting
    /// Whether the iPhone's app is connected to the relay.
    private(set) var isPhoneConnected = false
    /// When the iPhone was last connected; nil when it's never been.
    private(set) var lastSeen: Date?
    /// What the relay can push to the iPhone.
    private(set) var pushKinds: Set<PushKind> = []
    /// Whether the iPhone's app is open, and asked for the board.
    private(set) var hasAppeared = false
    /// The work on the iPhone's screen.
    private(set) var focused: WorkID?

    /// The board and the details last sent on this connection, as sent.
    var sentBoard: Board?
    var sentWork: [WorkID: WorkDetail] = [:]
    /// What the relay keeps for the iPhone: the feed's revision it was made
    /// at.
    var snapshotRevision: UInt64?

    private let environment: PhoneEnvironment
    private let scheduler: any Scheduler
    private let cipher: LinkCipher
    private let pushKey: PushKey
    private var sender: LinkSender
    private var receiver: LinkReceiver
    private var relay: (any RelayLink)?
    private var reading: Task<Void, Never>?
    private var outbox: [Item] = []
    private var sending: Task<Void, Never>?
    private var connectionWaiters: [CheckedContinuation<Void, Never>] = []

    /// What's sent before the connection ends for good: nothing else is.
    private var isEnding = false

    private enum Item {
        case message(MacMessage)
        case snapshot(LinkSnapshot, revision: UInt64)
        case alert(AlertContent, collapse: String, at: Date)
        case activity(ActivityEvent, ActivityContent)
    }

    init(_ pairing: Pairing, environment: AppEnvironment) {
        self.pairing = pairing
        self.environment = environment.phone
        scheduler = environment.scheduler
        cipher = LinkCipher(pairing, side: .mac)
        pushKey = PushKey(pairing)
        sender = LinkSender(cipher)
        receiver = LinkReceiver(cipher)
    }

    /// Whether the iPhone shows what it's sent now.
    var isWatching: Bool {
        connection == .connected && isPhoneConnected && hasAppeared
    }

    // MARK: Connecting

    /// Connects, and stays connected until `stop()`.
    func start() {
        guard relay == nil else {
            return
        }
        let relay = environment.connect(RelayEndpoint(pairing, side: .mac))
        self.relay = relay
        connection = .connecting
        reading = Task { [weak self] in
            await relay.start()
            for await event in relay.events {
                guard let self, !Task.isCancelled else {
                    return
                }
                self.receive(event)
            }
        }
        delegate?.linkDidChange(self)
    }

    /// Disconnects. What's waiting to be sent is dropped.
    func stop() async {
        let relay = relay
        self.relay = nil
        reading?.cancel()
        reading = nil
        outbox = []
        connection = .connecting
        phoneLeft()
        delegate?.linkDidChange(self)
        resumeConnectionWaiters()
        await relay?.stop()
    }

    /// Connects again after the Mac slept, or, when it's only waiting to
    /// try again, tries now.
    func retry() async {
        if relay != nil, connection != .refused {
            await relay?.retryNow()
            return
        }
        await stop()
        start()
    }

    /// Waits until it's connected, stopped, or refused.
    func waitUntilConnected() async {
        guard relay != nil, connection == .connecting else {
            return
        }
        await withCheckedContinuation { connectionWaiters.append($0) }
    }

    private func resumeConnectionWaiters() {
        let waiters = connectionWaiters
        connectionWaiters = []
        for waiter in waiters {
            waiter.resume()
        }
    }

    private func phoneLeft() {
        if isPhoneConnected {
            isPhoneConnected = false
            lastSeen = scheduler.now
        }
        hasAppeared = false
        focused = nil
        sentBoard = nil
        sentWork = [:]
    }

    // MARK: Receiving

    private func receive(_ event: RelayEvent) {
        switch event {
        case .connected(let status):
            connection = .connected
            // The iPhone may have stayed at the relay while the Mac was
            // away: then it still shows what it last asked for.
            if !status.isPeerConnected {
                phoneLeft()
                lastSeen = status.peerLastSeen ?? lastSeen
            }
            isPhoneConnected = status.isPeerConnected
            pushKinds = status.pushKinds
            sentBoard = nil
            sentWork = [:]
            resumeConnectionWaiters()
            sendNext()
        case .disconnected:
            connection = .connecting
        case .peer(let connected):
            phoneLeft()
            isPhoneConnected = connected
        case .pushKinds(let kinds):
            pushKinds = kinds
        case .frame(let frame):
            receive(frame)
            return
        case .snapshot:
            return
        case .refused(let refusal):
            logger.info("The relay refused a pairing's connection: \(refusal.rawValue)")
            connection = .refused
            phoneLeft()
            resumeConnectionWaiters()
            if refusal == .noChannel || refusal == .closed {
                delegate?.linkDidEnd(self)
                return
            }
        }
        delegate?.linkDidChange(self)
    }

    private func receive(_ frame: Data) {
        do {
            guard let message = try receiver.receive(PhoneMessage.self, frame) else {
                return
            }
            switch message {
            case .appeared:
                hasAppeared = true
                sentBoard = nil
            case .focused(let work):
                focused = work
            case .request, .setViewed, .unpaired:
                break
            }
            delegate?.link(self, received: message)
        } catch {
            logger.error("Could not read what an iPhone sent: \(String(describing: error), privacy: .public)")
        }
    }

    // MARK: Sending

    func send(_ message: MacMessage) {
        switch message {
        case .board:
            outbox.removeAll { if case .message(.board) = $0 { true } else { false } }
        case .work(let detail):
            outbox.removeAll { if case .message(.work(let waiting)) = $0 { waiting.id == detail.id } else { false } }
        case .reply, .leaving, .unpaired:
            break
        }
        enqueue(.message(message))
    }

    /// Leaves a snapshot for the iPhone at the relay. `snapshotRevision`
    /// is `revision` once the relay has it.
    func keep(_ snapshot: LinkSnapshot, revision: UInt64) {
        outbox.removeAll { if case .snapshot = $0 { true } else { false } }
        enqueue(.snapshot(snapshot, revision: revision))
    }

    /// Notifies, if the relay can push to the iPhone. Without a connection,
    /// it waits for one, up to `alertLifetime`.
    func alert(_ content: AlertContent, collapse: String) {
        outbox.removeAll { if case .alert(_, collapse, _) = $0 { true } else { false } }
        enqueue(.alert(content, collapse: collapse, at: scheduler.now))
    }

    func updateActivity(_ event: ActivityEvent, _ content: ActivityContent) {
        enqueue(.activity(event, content))
    }

    /// Tells the iPhone it's unpaired, if it's there, in place of
    /// everything that waits to be sent, and disconnects within `limit`.
    func end(limit: Duration) async {
        delegate = nil
        outbox = []
        send(.unpaired)
        isEnding = true
        await wait(atMost: limit, scheduler) {
            await self.delivered()
        }
        await stop()
    }

    /// Waits until everything asked for has been sent, or dropped for want
    /// of a connection.
    func sent() async {
        while let sending {
            await sending.value
        }
    }

    /// Waits until the relay has everything asked for: `stop()` could lose
    /// what was only sent.
    func delivered() async {
        await sent()
        if connection == .connected {
            try? await relay?.flush()
        }
    }

    private func enqueue(_ item: Item) {
        guard !isEnding else {
            return
        }
        outbox.append(item)
        sendNext()
    }

    /// Sends what's waiting, in order. Without a connection, messages are
    /// for nobody (the iPhone asks again when it's back) and go; the rest
    /// waits for one.
    private func sendNext() {
        guard connection == .connected else {
            outbox.removeAll { if case .message = $0 { true } else { false } }
            return
        }
        guard sending == nil, !outbox.isEmpty else {
            return
        }
        sending = Task {
            while let relay = self.relay, connection == .connected, !outbox.isEmpty {
                let item = outbox.removeFirst()
                do {
                    try await send(item, to: relay)
                } catch {
                    logger.info("Could not send to an iPhone: \(String(describing: error), privacy: .public)")
                }
            }
            sending = nil
        }
    }

    private func send(_ item: Item, to relay: any RelayLink) async throws {
        switch item {
        case .message(let message):
            // Sealed one at a time and sent in the order they're made.
            let (sender, frames) = try await Self.frames(for: message, sender)
            self.sender = sender
            for frame in frames {
                try await relay.send(frame)
            }
        case .snapshot(let snapshot, let revision):
            try await relay.keepSnapshot(await Self.seal(snapshot, cipher))
            snapshotRevision = revision
        case .alert(let content, let collapse, let date):
            guard pushKinds.contains(.alert), scheduler.now.timeIntervalSince(date) < Self.alertLifetime else {
                return
            }
            try await relay.pushAlert(pushKey.seal(content), collapse: collapse)
        case .activity(let event, let content):
            try await relay.pushActivity(event, pushKey.seal(content))
        }
    }

    @concurrent
    private static func frames(for message: MacMessage, _ sender: LinkSender) async throws -> (LinkSender, [Data]) {
        var sender = sender
        let frames = try sender.frames(for: message)
        return (sender, frames)
    }

    /// Seals a snapshot, leaving out what makes it larger than the relay
    /// keeps: its last diffs, then its last details.
    @concurrent
    private static func seal(_ snapshot: LinkSnapshot, _ cipher: LinkCipher) async throws -> Data {
        var snapshot = snapshot
        while true {
            let sealed = try cipher.seal(snapshot, as: .snapshot)
            if sealed.count <= RelayConnection.maximumSnapshotSize {
                return sealed
            }
            let share = Double(RelayConnection.maximumSnapshotSize) / Double(sealed.count)
            if !snapshot.diffs.isEmpty {
                snapshot.diffs.removeLast(max(1, Int(Double(snapshot.diffs.count) * (1 - share))))
            } else if !snapshot.details.isEmpty {
                snapshot.details.removeLast(max(1, Int(Double(snapshot.details.count) * (1 - share))))
            } else {
                throw LinkError.tooLarge
            }
        }
    }
}
