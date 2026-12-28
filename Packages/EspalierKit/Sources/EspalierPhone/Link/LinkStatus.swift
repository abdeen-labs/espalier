// How things are between this iPhone and the Mac.

import EspalierLink
import Foundation

nonisolated public enum LinkStatus: Sendable, Equatable {
    /// Reaching the relay, or waiting to hear whether the Mac is there.
    case connecting
    /// The Mac is there, and says what changes as it does.
    case live
    /// The relay is there and the Mac isn't.
    case away(LinkAbsence)
    /// The iPhone has no internet connection.
    case offline
    /// There's internet, and the relay doesn't answer.
    case unreachable
}

/// The Mac being away.
nonisolated public struct LinkAbsence: Sendable, Equatable, Codable {
    /// When it left, if that's known.
    public var since: Date?
    /// Why, if it said.
    public var reason: MacAbsence?

    public init(since: Date?, reason: MacAbsence?) {
        self.since = since
        self.reason = reason
    }
}

/// Why something asked of the Mac didn't come.
nonisolated public enum LinkRequestFailure: Error, Sendable, Equatable {
    /// The Mac isn't there; it's asked again once it is.
    case notConnected
    /// The Mac is there and didn't answer.
    case timedOut
    /// The worktree, commit, or file is gone.
    case notFound
    /// Git failed on the Mac.
    case failed
}

/// Why a pairing ended.
nonisolated public enum PairingEnd: Sendable, Equatable {
    /// The Mac removed this iPhone, or the relay has no channel for it.
    case byMac
    case byUser
}
