// Pairing from a code: this iPhone answers the Mac on the code's channel,
// and once the Mac welcomes it, the pairing is made.

import EspalierLink
import Foundation
import Observation

/// Why a pairing didn't happen.
nonisolated public enum PairingFailure: Sendable, Equatable {
    /// The code is too old, or an iPhone used it.
    case codeExpired
    /// The relay is there, and the Mac didn't answer.
    case noAnswer
    /// The relay can't be reached.
    case noConnection
    /// The code can't be answered, or the pairing kept.
    case failed
}

@Observable
public final class PairingModel {
    public enum State: Equatable {
        /// Waiting for a code.
        case ready
        case pairing(macName: String)
        case failed(PairingFailure, macName: String)
    }

    public private(set) var state: State = .ready
    @ObservationIgnored private let services: PhoneServices
    @ObservationIgnored private var attempt: Task<Pairing?, Never>?

    /// How long the Mac has to answer.
    static let timeout = Duration.seconds(25)

    init(services: PhoneServices) {
        self.services = services
    }

    /// Pairs with the Mac whose code it is; nil when it doesn't work, or
    /// another attempt took its place.
    func pair(with code: PairingCode) async -> Pairing? {
        attempt?.cancel()
        state = .pairing(macName: code.macName)
        let attempt = Task { () -> Pairing? in
            let result = await run(code)
            guard !Task.isCancelled else {
                return nil
            }
            switch result {
            case .success(let pairing):
                state = .ready
                return pairing
            case .failure(let reason):
                state = .failed(reason.failure, macName: code.macName)
                return nil
            }
        }
        self.attempt = attempt
        return await attempt.value
    }

    /// Goes back to waiting for a code.
    public func reset() {
        attempt?.cancel()
        attempt = nil
        state = .ready
    }

    /// The pairing couldn't be kept.
    func failToKeep(macName: String) {
        state = .failed(.failed, macName: macName)
    }

    private struct Failed: Error {
        var failure: PairingFailure
    }

    private func run(_ code: PairingCode) async -> Result<Pairing, Failed> {
        guard let answer = try? PairingAnswer(to: code, phoneName: services.phoneName(), now: services.now()) else {
            return .failure(Failed(failure: .failed))
        }
        let connection = services.connect(answer.endpoint)
        let timeout = Task {
            try? await services.sleep(Self.timeout)
            if !Task.isCancelled {
                // Its events end, and with them the wait below.
                await connection.stop()
            }
        }
        defer { timeout.cancel() }
        let result = await withTaskCancellationHandler {
            await converse(connection, answer)
        } onCancel: {
            Task { await connection.stop() }
        }
        await connection.stop()
        return result
    }

    private func converse(_ connection: any LinkConnection, _ answer: PairingAnswer) async -> Result<Pairing, Failed> {
        await connection.start()
        var reachedRelay = false
        var drops = 0
        for await event in connection.events {
            switch event {
            case .connected(let status):
                reachedRelay = true
                if status.isPeerConnected {
                    try? await connection.send(answer.hello)
                }
            case .peer(connected: true):
                try? await connection.send(answer.hello)
            case .frame(let frame):
                if answer.isWelcome(frame) {
                    return .success(answer.pairing)
                }
            case .refused:
                return .failure(Failed(failure: .codeExpired))
            case .disconnected:
                drops += 1
                if !reachedRelay, drops >= LinkModel.failureLimit {
                    return .failure(Failed(failure: .noConnection))
                }
            case .peer, .pushKinds, .snapshot:
                break
            }
        }
        return .failure(Failed(failure: reachedRelay ? .noAnswer : .noConnection))
    }
}
