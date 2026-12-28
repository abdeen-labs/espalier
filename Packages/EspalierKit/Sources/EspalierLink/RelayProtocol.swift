// What a side and the relay say to each other. docs/RELAY.md describes it;
// relay/ is the other end. Sealed frames go as binary WebSocket messages, a
// byte for what the relay does with one before it; everything else is JSON
// in text messages.

import Foundation

/// What the relay does with a binary message.
enum RelayFrameKind: UInt8 {
    /// Pass it to the other side, if it's connected.
    case live = 1
    /// Keep it, in place of the last one, for the iPhone. (To the iPhone:
    /// what the relay kept.)
    case snapshot = 2
}

/// What the relay can push to the iPhone.
public enum PushKind: String, Sendable, Codable, CaseIterable {
    /// A notification.
    case alert
    /// Starts the Live Activity.
    case activityStart = "activity-start"
    /// Updates the Live Activity that's running, or ends it.
    case activity
}

public enum ActivityEvent: String, Sendable, Codable {
    case start, update, end
}

/// A token Apple gave the iPhone, for the relay to push with.
public struct PushToken: Sendable, Equatable, Codable {
    public enum Environment: String, Sendable, Codable {
        case sandbox, production
    }

    public var kind: PushKind
    /// In hexadecimal; nil forgets the one the relay has.
    public var token: String?
    public var environment: Environment
    /// The app's bundle identifier.
    public var topic: String

    public init(kind: PushKind, token: Data?, environment: Environment, topic: String) {
        self.kind = kind
        self.token = token.map { $0.map { String(format: "%02x", $0) }.joined() }
        self.environment = environment
        self.topic = topic
    }
}

/// JSON to the relay.
enum RelayCommand: Encodable, Equatable {
    case pushToken(PushToken)
    /// - Parameter collapse: Notifications with the same ID replace each
    ///   other.
    case pushAlert(sealed: Data, collapse: String)
    case pushActivity(ActivityEvent, sealed: Data)
    /// Forget the channel: the pairing is over.
    case closeChannel

    enum CodingKeys: String, CodingKey {
        case type, kind, token, environment, topic, sealed, collapse, event
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .pushToken(let token):
            try container.encode("push-token", forKey: .type)
            try container.encode(token.kind, forKey: .kind)
            try container.encode(token.token, forKey: .token)
            try container.encode(token.environment, forKey: .environment)
            try container.encode(token.topic, forKey: .topic)
        case .pushAlert(let sealed, let collapse):
            try container.encode("push-alert", forKey: .type)
            try container.encode(sealed.base64EncodedString(), forKey: .sealed)
            try container.encode(collapse, forKey: .collapse)
        case .pushActivity(let event, let sealed):
            try container.encode("push-activity", forKey: .type)
            try container.encode(event, forKey: .event)
            try container.encode(sealed.base64EncodedString(), forKey: .sealed)
        case .closeChannel:
            try container.encode("close-channel", forKey: .type)
        }
    }
}

/// JSON from the relay.
enum RelayNotice: Decodable, Equatable {
    /// The connection is up.
    case ready(RelayStatus)
    case peer(connected: Bool)
    /// The kinds the relay has a token for changed (to the Mac).
    case pushKinds(Set<PushKind>)

    enum CodingKeys: String, CodingKey {
        case type, peer, peerLastSeen, pushKinds, connected
    }

    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        switch try container.decode(String.self, forKey: .type) {
        case "ready":
            self = .ready(RelayStatus(
                isPeerConnected: try container.decode(Bool.self, forKey: .peer),
                peerLastSeen: try container.decodeIfPresent(Double.self, forKey: .peerLastSeen).map { Date(timeIntervalSince1970: $0) },
                pushKinds: Self.kinds(try container.decode([String].self, forKey: .pushKinds))
            ))
        case "peer":
            self = .peer(connected: try container.decode(Bool.self, forKey: .connected))
        case "push-kinds":
            self = .pushKinds(Self.kinds(try container.decode([String].self, forKey: .pushKinds)))
        case let type:
            throw DecodingError.dataCorruptedError(forKey: .type, in: container, debugDescription: "Unknown notice \(type)")
        }
    }

    private static func kinds(_ names: [String]) -> Set<PushKind> {
        Set(names.compactMap(PushKind.init))
    }
}

/// How things are at the relay as a side connects.
public struct RelayStatus: Sendable, Equatable {
    public var isPeerConnected: Bool
    /// When the other side was last connected, if it isn't.
    public var peerLastSeen: Date?
    /// What the relay can push.
    public var pushKinds: Set<PushKind>

    public init(isPeerConnected: Bool, peerLastSeen: Date? = nil, pushKinds: Set<PushKind> = []) {
        self.isPeerConnected = isPeerConnected
        self.peerLastSeen = peerLastSeen
        self.pushKinds = pushKinds
    }
}

/// Why the relay closed a connection for good: trying again won't help.
public enum RelayRefusal: Int, Sendable, Equatable {
    /// The token isn't the channel's.
    case unauthorized = 4001
    /// There's no such channel: the Mac hasn't opened it, or it was closed.
    case noChannel = 4004
    /// This side connected again elsewhere.
    case replaced = 4009
    /// The other side ended the pairing.
    case closed = 4010
}

/// A channel at a relay, and who's connecting.
public struct RelayEndpoint: Sendable, Equatable {
    public let relay: URL
    public let channel: ChannelID
    public let token: String
    public let side: LinkSide

    public init(relay: URL, channel: ChannelID, token: String, side: LinkSide) {
        self.relay = relay
        self.channel = channel
        self.token = token
        self.side = side
    }

    public init(_ pairing: Pairing, side: LinkSide) {
        self.init(relay: pairing.relay, channel: pairing.channel, token: pairing.relayToken, side: side)
    }

    /// `wss://relay/v1/channels/<channel>/<side>`, with the token in a
    /// header.
    var request: URLRequest {
        var components = URLComponents(url: relay.appending(components: "v1", "channels", channel.description, side.rawValue), resolvingAgainstBaseURL: false)
        components?.scheme = relay.scheme?.lowercased() == "http" ? "ws" : "wss"
        guard let url = components?.url else {
            preconditionFailure("A relay's URL always has the channel's")
        }
        var request = URLRequest(url: url, timeoutInterval: 20)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        return request
    }
}
