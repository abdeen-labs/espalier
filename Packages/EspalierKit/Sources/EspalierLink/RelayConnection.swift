// A connection to the relay that stays up: it connects, answers pings,
// and after it drops, connects again, waiting longer after each failure.

import Foundation
import os

private let logger = Logger(subsystem: "dev.abdeen.espalier", category: "relay")

/// What happens on a connection.
public enum RelayEvent: Sendable, Equatable {
    case connected(RelayStatus)
    /// It dropped, or couldn't connect; it tries again on its own.
    case disconnected
    /// The other side came or went.
    case peer(connected: Bool)
    case pushKinds(Set<PushKind>)
    /// A sealed live frame from the other side.
    case frame(Data)
    /// The sealed snapshot the relay kept (to the iPhone).
    case snapshot(Data)
    /// The relay won't have this connection. It's over; no events follow.
    case refused(RelayRefusal)
}

/// One side's connection to its channel.
public actor RelayConnection {
    /// The most bytes in a WebSocket message, as the relay has it.
    public static let maximumMessageSize = 2 * 1024 * 1024
    /// The most bytes a sealed snapshot can have.
    public static let maximumSnapshotSize = maximumMessageSize - 1

    /// What happens, in order. For one reader.
    public nonisolated let events: AsyncStream<RelayEvent>

    private let endpoint: RelayEndpoint
    private let session: URLSession
    private let continuation: AsyncStream<RelayEvent>.Continuation
    private let pingInterval: Duration
    private var socket: URLSessionWebSocketTask?
    private var isReady = false
    private var failures = 0
    private var running: Task<Void, Never>?
    /// The connection now, or being made; ends with why the relay closed it.
    private var connecting: Task<RelayRefusal?, Never>?
    private var retryWait: Task<Void, Never>?

    public init(_ endpoint: RelayEndpoint, session: URLSession = .shared, pingInterval: Duration = .seconds(25)) {
        self.endpoint = endpoint
        self.session = session
        self.pingInterval = pingInterval
        (events, continuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded)
    }

    /// Connects, and stays connected until `stop()`.
    public func start() {
        guard running == nil else {
            return
        }
        running = Task { await run() }
    }

    /// Disconnects for good. `events` ends.
    public func stop() {
        running?.cancel()
        connecting?.cancel()
        retryWait?.cancel()
        socket?.cancel(with: .normalClosure, reason: nil)
        continuation.finish()
    }

    /// Connects again at once if it's waiting to (the app came to the
    /// front, or the Mac woke).
    public func retryNow() {
        failures = 0
        retryWait?.cancel()
    }

    // MARK: Sending

    /// Passes a sealed frame to the other side.
    public func send(_ frame: Data) async throws {
        try await sendBinary(.live, frame)
    }

    /// Leaves a sealed snapshot for the iPhone, in place of the last.
    public func keepSnapshot(_ sealed: Data) async throws {
        try await sendBinary(.snapshot, sealed)
    }

    public func register(_ token: PushToken) async throws {
        try await send(.pushToken(token))
    }

    /// Pushes a notification whose text is `sealed`.
    public func pushAlert(_ sealed: Data, collapse: String) async throws {
        try await send(.pushAlert(sealed: sealed, collapse: collapse))
    }

    public func pushActivity(_ event: ActivityEvent, _ sealed: Data) async throws {
        try await send(.pushActivity(event, sealed: sealed))
    }

    /// Makes the relay forget the channel, for unpairing. Returns once it
    /// has: `stop()` can lose what was sent just before it. Throws when the
    /// connection ends before the relay says so.
    public func closeChannel() async throws {
        let connection = connecting
        try await send(.closeChannel)
        guard await connection?.value == .closed else {
            throw LinkError.notConnected
        }
    }

    /// Waits until the relay has everything sent before, by a ping it
    /// answers after them: `stop()` can lose what was sent just before it.
    public func flush() async throws {
        guard isReady, let socket, await Self.ping(socket) else {
            throw LinkError.notConnected
        }
    }

    private func sendBinary(_ kind: RelayFrameKind, _ sealed: Data) async throws {
        guard sealed.count < Self.maximumMessageSize else {
            throw LinkError.tooLarge
        }
        guard isReady, let socket else {
            throw LinkError.notConnected
        }
        try await socket.send(.data(Data([kind.rawValue]) + sealed))
    }

    private func send(_ command: RelayCommand) async throws {
        guard isReady, let socket else {
            throw LinkError.notConnected
        }
        try await socket.send(.string(String(decoding: JSONEncoder().encode(command), as: UTF8.self)))
    }

    // MARK: Staying connected

    private func run() async {
        while !Task.isCancelled {
            let connection = Task { await connectOnce() }
            connecting = connection
            let refusal = await connection.value
            if Task.isCancelled {
                break
            }
            if let refusal {
                logger.info("The relay refused the connection: \(refusal.rawValue)")
                continuation.yield(.refused(refusal))
                continuation.finish()
                return
            }
            continuation.yield(.disconnected)
            failures += 1
            await waitToRetry()
        }
    }

    /// Connects and reads until it drops. Returns why, when the relay won't
    /// have it.
    private func connectOnce() async -> RelayRefusal? {
        let socket = session.webSocketTask(with: endpoint.request)
        socket.maximumMessageSize = Self.maximumMessageSize
        self.socket = socket
        socket.resume()
        let pings = Task { [pingInterval] in
            while !Task.isCancelled {
                try? await Task.sleep(for: pingInterval)
                guard !Task.isCancelled, await Self.ping(socket) else {
                    // No answer: the connection is dead, though the system
                    // may not know.
                    socket.cancel(with: .goingAway, reason: nil)
                    return
                }
            }
        }
        defer {
            pings.cancel()
            isReady = false
            self.socket = nil
            socket.cancel(with: .goingAway, reason: nil)
        }
        do {
            while !Task.isCancelled {
                receive(try await socket.receive())
            }
        } catch {
            logger.debug("The relay connection ended: \(error.localizedDescription, privacy: .public)")
        }
        return RelayRefusal(rawValue: socket.closeCode.rawValue)
    }

    private func receive(_ message: URLSessionWebSocketTask.Message) {
        switch message {
        case .data(let data):
            guard let first = data.first, let kind = RelayFrameKind(rawValue: first) else {
                return
            }
            let sealed = Data(data.dropFirst())
            continuation.yield(kind == .live ? .frame(sealed) : .snapshot(sealed))
        case .string(let text):
            guard let notice = try? JSONDecoder().decode(RelayNotice.self, from: Data(text.utf8)) else {
                logger.error("The relay sent something unknown")
                return
            }
            switch notice {
            case .ready(let status):
                isReady = true
                failures = 0
                continuation.yield(.connected(status))
            case .peer(let connected):
                continuation.yield(.peer(connected: connected))
            case .pushKinds(let kinds):
                continuation.yield(.pushKinds(kinds))
            }
        @unknown default:
            break
        }
    }

    /// Waits 1, 2, 4, … up to 60 seconds, give or take a quarter, or until
    /// `retryNow()`.
    private func waitToRetry() async {
        let seconds = min(pow(2, Double(min(failures - 1, 6))), 60) * Double.random(in: 0.75...1.25)
        let wait = Task { _ = try? await Task.sleep(for: .seconds(seconds)) }
        retryWait = wait
        await wait.value
        retryWait = nil
    }

    /// Whether the relay answers a ping within ten seconds.
    private static func ping(_ socket: URLSessionWebSocketTask) async -> Bool {
        await withTaskGroup(of: Bool.self) { group in
            group.addTask {
                await withCheckedContinuation { continuation in
                    let once = OSAllocatedUnfairLock<CheckedContinuation<Bool, Never>?>(initialState: continuation)
                    socket.sendPing { error in
                        // Called again, with an error, when the socket
                        // closes after it answered.
                        once.withLock { waiting in
                            waiting?.resume(returning: error == nil)
                            waiting = nil
                        }
                    }
                }
            }
            group.addTask {
                try? await Task.sleep(for: .seconds(10))
                if !Task.isCancelled {
                    // Its pong handler runs with an error, which ends the
                    // other task.
                    socket.cancel(with: .goingAway, reason: nil)
                }
                return false
            }
            let answered = await group.next() ?? false
            group.cancelAll()
            return answered
        }
    }
}
