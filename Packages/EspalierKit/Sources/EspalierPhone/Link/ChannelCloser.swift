// Closing the channels of pairings that ended here. What a pairing brought
// is deleted at once; its channel's name and token stay until the relay says
// it's closed, however long the iPhone is offline.

import EspalierLink
import EspalierPhoneData
import Foundation

final class ChannelCloser {
    private let services: PhoneServices
    private var running: Task<Void, Never>?
    private var watching: Task<Void, Never>?

    /// How long the relay has to close a channel before it's left for the
    /// next time.
    static let timeout = Duration.seconds(12)

    init(services: PhoneServices) {
        self.services = services
    }

    /// Remembers a channel, to close it.
    func add(_ closing: ChannelClosing) {
        let known = services.pairings.closings()
        if !known.contains(closing) {
            services.pairings.setClosings(known + [closing])
        }
    }

    func remove(_ closing: ChannelClosing) {
        services.pairings.setClosings(services.pairings.closings().filter { $0 != closing })
    }

    /// Closes what's left to be closed now, and each time there's a network
    /// again, until `stop()`.
    func start() {
        guard watching == nil else {
            return
        }
        watching = Task {
            for await isUp in services.reachability() where isUp {
                run()
            }
        }
    }

    func stop() {
        watching?.cancel()
        watching = nil
    }

    /// Tries to close every channel there's left to.
    func run() {
        guard running == nil, !services.pairings.closings().isEmpty else {
            return
        }
        running = Task {
            for closing in services.pairings.closings() where await close(closing) {
                remove(closing)
            }
            running = nil
        }
    }

    /// Waits for what's running, for tests.
    func settle() async {
        await running?.value
    }

    private func close(_ closing: ChannelClosing) async -> Bool {
        let connection = services.connect(closing.endpoint)
        return await services.bounded(connection, Self.timeout) {
            await connection.start()
            for await event in connection.events {
                switch event {
                case .connected:
                    if (try? await connection.closeChannel()) != nil {
                        return true
                    }
                case .refused(let refusal):
                    // Closed already, or never the relay's to close.
                    return refusal != .replaced
                case .disconnected, .peer, .pushKinds, .frame, .snapshot:
                    break
                }
            }
            return false
        }
    }
}

extension PhoneServices {
    /// Runs `work` on a connection, and stops the connection when it's done
    /// or its time is up, which ends the connection's events and what's
    /// waiting on it.
    func bounded(_ connection: any LinkConnection, _ limit: Duration, _ work: () async -> Bool) async -> Bool {
        let timeout = Task { [sleep] in
            try? await sleep(limit)
            if !Task.isCancelled {
                await connection.stop()
            }
        }
        let result = await work()
        timeout.cancel()
        await connection.stop()
        return result
    }
}
