// The iPhone app's models around Macs in this process, with time, the
// network, and the disk in the test's hands.

#if DEBUG
import EspalierLink
import EspalierPhoneData
import Foundation
import Observation
import TestSupport
import Testing

@testable import EspalierPhone

/// Sleeps that end when the test says so.
@MainActor @Observable
final class ManualSleeps {
    private var sleepers: [(id: UUID, duration: Duration, end: CheckedContinuation<Void, any Error>)] = []

    func count(_ duration: Duration) -> Int {
        sleepers.count { $0.duration == duration }
    }

    func sleep(_ duration: Duration) async throws {
        let id = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (end: CheckedContinuation<Void, any Error>) in
                if Task.isCancelled {
                    end.resume(throwing: CancellationError())
                } else {
                    sleepers.append((id, duration, end))
                }
            }
        } onCancel: {
            Task { @MainActor in self.cancel(id) }
        }
    }

    private func cancel(_ id: UUID) {
        if let index = sleepers.firstIndex(where: { $0.id == id }) {
            sleepers.remove(at: index).end.resume(throwing: CancellationError())
        }
    }

    /// Ends the sleeps that take `duration`, waiting for one to start.
    func finish(_ duration: Duration) async {
        await waitUntilObserved { self.count(duration) > 0 }
        let done = sleepers.filter { $0.duration == duration }
        sleepers.removeAll { $0.duration == duration }
        for sleeper in done {
            sleeper.end.resume()
        }
    }
}

@MainActor @Observable
final class PhoneHarness {
    /// When it all happens.
    static let start = Date(timeIntervalSince1970: 1_800_000_000)
    static let harbor = WorkID(rawValue: "harbor")
    static let tides = WorkID(rawValue: "tides")

    @ObservationIgnored let mac: LoopbackMac
    @ObservationIgnored let sleeps = ManualSleeps()
    @ObservationIgnored let pairings: MemoryPairingStore
    @ObservationIgnored let cache: URL
    @ObservationIgnored let shared: SharedStore
    @ObservationIgnored let defaults: TemporaryDefaults
    @ObservationIgnored var now = PhoneHarness.start.addingTimeInterval(3600)
    @ObservationIgnored private var others: [LoopbackMac] = []
    @ObservationIgnored private var networks: [AsyncStream<Bool>.Continuation] = []
    @ObservationIgnored var hasNetwork = true {
        didSet { networks.forEach { $0.yield(hasNetwork) } }
    }
    /// Grows as the Macs hear from the iPhone.
    private var events = 0

    /// - Parameter isPaired: Whether the iPhone and `mac` are paired, since
    ///   `start`.
    init(isPaired: Bool = true) throws {
        mac = LoopbackMac(name: "Studio", now: Self.start)
        let folder = try TemporaryDirectory.make()
        cache = folder.appending(component: "Link")
        let group = folder.appending(component: "Group")
        try FileManager.default.createDirectory(at: group, withIntermediateDirectories: true)
        shared = SharedStore(directory: group)
        defaults = try TemporaryDefaults()
        pairings = MemoryPairingStore(isPaired ? try mac.pair(now: Self.start) : nil)
        mac.onEvent = { [weak self] in self?.events += 1 }
    }

    /// Another Mac on the same relay.
    func anotherMac(_ name: String) -> LoopbackMac {
        let other = LoopbackMac(name: name, now: Self.start)
        other.onEvent = { [weak self] in self?.events += 1 }
        others.append(other)
        return other
    }

    var services: PhoneServices {
        PhoneServices(
            connect: { [self] endpoint in
                let owner = others.first { $0.code.channel == endpoint.channel || $0.pairing?.channel == endpoint.channel }
                return (owner ?? mac).connect(endpoint)
            },
            pairings: pairings,
            cacheDirectory: cache,
            shared: shared,
            defaults: defaults.defaults,
            now: { [self] in now },
            sleep: { [sleeps] in try await sleeps.sleep($0) },
            reachability: { [self] in
                AsyncStream { continuation in
                    networks.append(continuation)
                    continuation.yield(hasNetwork)
                }
            },
            phoneName: { "iPhone" }
        )
    }

    func link() throws -> LinkModel {
        LinkModel(try #require(mac.pairing), services: services)
    }

    /// A link that has the Mac's board, over a connection.
    func liveLink() async throws -> LinkModel {
        if mac.board == nil {
            mac.board = board(at: 10)
        }
        let link = try link()
        link.connect()
        await waitUntilObserved { link.board != nil }
        return link
    }

    /// Waits until a Mac has heard what `condition` looks for.
    func heard(_ condition: @escaping @MainActor () -> Bool) async {
        await waitUntilObserved { [self] in
            _ = events
            return condition()
        }
    }

    /// How many times the Mac was asked something.
    var requestCount: Int {
        mac.received.count {
            if case .request = $0 { true } else { false }
        }
    }

    func folder(_ pairing: Pairing) -> URL {
        cache.appending(component: pairing.channel.description)
    }

    func exists(_ file: URL) -> Bool {
        FileManager.default.fileExists(atPath: file.path(percentEncoded: false))
    }

    // MARK: Data

    static func time(_ minutes: Double) -> Date {
        start.addingTimeInterval(minutes * 60)
    }

    /// A board `minutes` after the start, with the work named, each with
    /// activity then.
    func board(at minutes: Double, _ work: [WorkID] = [harbor, tides]) -> Board {
        Board(asOf: Self.time(minutes), work: work.map { card($0, .changingNow, activity: minutes) }, quietRepositoryCount: 0)
    }

    func card(_ id: WorkID, _ state: WorkState, activity minutes: Double) -> WorkCard {
        WorkCard(id: id, title: id.rawValue, head: nil, state: state, lastActivity: Self.time(minutes))
    }

    func detail(at minutes: Double, _ files: [WorkFile], id: WorkID = harbor) -> WorkDetail {
        WorkDetail(id: id, asOf: Self.time(minutes), baseName: "main", commits: [], commitCount: 0, files: files, hasUncommittedChanges: true)
    }

    static func file(_ path: String, content: String = "1", mark: ViewedMark = .notViewed) -> WorkFile {
        WorkFile(id: FileID(rawValue: path), path: path, status: .modified, additions: 1, deletions: 0, contentID: content, mark: mark)
    }
}
#endif
