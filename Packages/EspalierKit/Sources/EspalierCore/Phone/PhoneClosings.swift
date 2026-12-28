import EspalierLink
import EspalierSupport
import Foundation
import os

private let logger = Log.logger(category: "phone")

/// Has the relay forget the channels of unpaired iPhones, with the snapshots
/// kept on them.
///
/// Each stays in the Keychain, without the pairing's keys, until the relay
/// has forgotten the channel. Its connection retries by itself, so one
/// unpaired without a network closes when it's back, or after the next
/// launch. An iPhone that connects to a closed channel learns that it's
/// unpaired.
@MainActor
final class PhoneClosings {
    /// The Keychain items' service.
    nonisolated static let secretService = "Espalier - unpaired iPhone"

    /// A channel, and what the relay asks for to close it.
    struct Closing: Codable, Sendable, Equatable {
        let relay: URL
        let channel: ChannelID
        let token: String
    }

    private let environment: AppEnvironment
    private let store: PreferenceStore
    private var running: [ChannelID: (relay: any RelayLink, task: Task<Void, Never>)] = [:]

    init(environment: AppEnvironment) {
        self.environment = environment
        store = PreferenceStore(environment.defaults.defaults)
    }

    var isEmpty: Bool {
        running.isEmpty
    }

    /// Goes on with the ones an earlier launch didn't finish.
    func load() async {
        let channels = store.getStringArray(PreferenceKey.closingPhones)
        guard !channels.isEmpty else {
            return
        }
        for closing in await Self.read(channels, environment.secrets) {
            start(closing)
        }
    }

    @concurrent
    private static func read(_ channels: [String], _ secrets: any SecretStore) async -> [Closing] {
        channels.compactMap { channel in
            do {
                return try secrets.secret(service: secretService, account: channel).map {
                    try JSONDecoder().decode(Closing.self, from: Data($0.utf8))
                }
            } catch {
                logger.error("Could not read an unpaired iPhone's channel: \(error.localizedDescription, privacy: .public)")
                return nil
            }
        }
    }

    /// Keeps what closing a pairing's channel takes, to `start(_:)` once
    /// nothing else is connected to it.
    func keep(_ pairing: Pairing) -> Closing {
        let closing = Closing(relay: pairing.relay, channel: pairing.channel, token: pairing.relayToken)
        let channel = closing.channel.description
        do {
            let secret = String(decoding: try JSONEncoder().encode(closing), as: UTF8.self)
            try environment.secrets.setSecret(secret, service: Self.secretService, account: channel)
            store.setStringArray(PreferenceKey.closingPhones, store.getStringArray(PreferenceKey.closingPhones).filter { $0 != channel } + [channel])
        } catch {
            // This launch still closes it.
            logger.error("Could not keep an unpaired iPhone's channel: \(error.localizedDescription, privacy: .public)")
        }
        return closing
    }

    private func forget(_ closing: Closing) {
        let channel = closing.channel.description
        store.setStringArray(PreferenceKey.closingPhones, store.getStringArray(PreferenceKey.closingPhones).filter { $0 != channel })
        do {
            try environment.secrets.deleteSecret(service: Self.secretService, account: channel)
        } catch {
            logger.error("Could not delete an unpaired iPhone's channel: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// Connects to the channel and closes it, however long that takes.
    func start(_ closing: Closing) {
        guard running[closing.channel] == nil else {
            return
        }
        let relay = environment.phone.connect(RelayEndpoint(relay: closing.relay, channel: closing.channel, token: closing.token, side: .mac))
        let task = Task {
            await relay.start()
            if await Self.close(relay) {
                forget(closing)
            }
            await relay.stop()
            running[closing.channel] = nil
        }
        running[closing.channel] = (relay, task)
    }

    /// Whether there's nothing left to close.
    private static func close(_ relay: any RelayLink) async -> Bool {
        for await event in relay.events {
            switch event {
            case .connected:
                do {
                    try await relay.closeChannel()
                    return true
                } catch {
                    // It dropped first; it connects again.
                    continue
                }
            case .refused(.noChannel), .refused(.closed):
                return true
            case .refused(.unauthorized):
                // The channel isn't this Mac's to close.
                return true
            case .refused, .disconnected, .peer, .pushKinds, .frame, .snapshot:
                continue
            }
        }
        return false
    }

    /// Tries again now: the Mac woke.
    func retry() {
        for (relay, _) in running.values {
            Task { await relay.retryNow() }
        }
    }

    /// Stops trying until the next launch.
    func stop() {
        for (_, task) in running.values {
            task.cancel()
        }
    }

    /// Waits until every channel is closed.
    func idle() async {
        while let (_, task) = running.values.first {
            await task.value
        }
    }
}
