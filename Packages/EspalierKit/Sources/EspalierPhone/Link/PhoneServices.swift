// What the models reach outside themselves for, so tests stand in for it:
// the relay, the Keychain, the disk, the clock, and the network's state.

import EspalierLink
import EspalierPhoneData
import Foundation
import Network

/// A connection to a relay channel.
nonisolated public protocol LinkConnection: Sendable {
    /// What happens, in order, for one reader.
    var events: AsyncStream<RelayEvent> { get }
    func start() async
    /// Disconnects for good, and ends `events`.
    func stop() async
    func retryNow() async
    func send(_ frame: Data) async throws
    func register(_ token: PushToken) async throws
    func closeChannel() async throws
}

extension RelayConnection: LinkConnection {}

public struct PhoneServices {
    public var connect: (RelayEndpoint) -> any LinkConnection
    public var pairings: any PairingStoring
    /// The folder everything received is kept under.
    public var cacheDirectory: URL
    public var shared: SharedStore
    public var defaults: UserDefaults
    public var now: () -> Date
    public var sleep: @Sendable (Duration) async throws -> Void
    /// Whether there's a network, now and each time that changes.
    public var reachability: () -> AsyncStream<Bool>
    /// This iPhone's name, as the Mac shows it.
    public var phoneName: () -> String

    public init(
        connect: @escaping (RelayEndpoint) -> any LinkConnection,
        pairings: any PairingStoring,
        cacheDirectory: URL,
        shared: SharedStore,
        defaults: UserDefaults,
        now: @escaping () -> Date = Date.init,
        sleep: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) },
        reachability: @escaping () -> AsyncStream<Bool> = PhoneServices.networkReachability,
        phoneName: @escaping () -> String
    ) {
        self.connect = connect
        self.pairings = pairings
        self.cacheDirectory = cacheDirectory
        self.shared = shared
        self.defaults = defaults
        self.now = now
        self.sleep = sleep
        self.reachability = reachability
        self.phoneName = phoneName
    }

    /// The app's own.
    public static func live(phoneName: @escaping () -> String) -> PhoneServices {
        PhoneServices(
            connect: { RelayConnection($0) },
            pairings: KeychainPairingStore(),
            cacheDirectory: .applicationSupportDirectory.appending(component: "Link"),
            shared: SharedStore(),
            defaults: .standard,
            phoneName: phoneName
        )
    }

    nonisolated public static func networkReachability() -> AsyncStream<Bool> {
        AsyncStream { continuation in
            let monitor = NWPathMonitor()
            monitor.pathUpdateHandler = { continuation.yield($0.status != .unsatisfied) }
            continuation.onTermination = { _ in monitor.cancel() }
            monitor.start(queue: DispatchQueue(label: "dev.abdeen.espalier.ios.network"))
        }
    }
}
