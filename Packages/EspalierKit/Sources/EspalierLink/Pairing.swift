// Pairing. The Mac shows a code with a one-time secret and its public key;
// the iPhone answers, through the relay, with its own public key sealed
// under that secret; and both make the same key from the two (X25519), which
// neither the code nor the relay's traffic gives away. A code is good for
// one iPhone, for `PairingInvitation.lifetime`.
//
// They pair on a channel of the code's, and leave it for one whose name and
// token come from the new key, so whoever saw the code knows neither. The
// Mac opens that channel before it sends its welcome: the iPhone goes there
// as soon as it has it.
//
//   Mac                          relay                         iPhone
//    |  shows the code: channel, secret, public key  - - - - -> |
//    |<------------------- PairingHello, under the secret ------|
//    |-------------------- PairingWelcome, under the new key -->|

import CryptoKit
import Foundation

/// A relay channel's name: 16 bytes, random or from a random key. The relay sees it.
public struct ChannelID: Hashable, Sendable, Codable, CustomStringConvertible {
    public let data: Data

    public init() {
        data = randomBytes(16)
    }

    /// The first 16 bytes of a key.
    init(_ key: SymmetricKey) {
        data = key.withUnsafeBytes { Data($0.prefix(16)) }
    }

    public init?(_ string: String) {
        guard let data = Data(base64URL: string), data.count == 16 else {
            return nil
        }
        self.data = data
    }

    /// In base64url, as the relay's paths have it.
    public var description: String {
        data.base64URL
    }
}

/// What's in the code the Mac shows.
public struct PairingCode: Sendable, Equatable {
    public static let version = 1

    public let relay: URL
    public let channel: ChannelID
    /// 32 random bytes.
    public let secret: Data
    /// The Mac's X25519 public key.
    public let macKey: Data
    public let macName: String

    public init(relay: URL, channel: ChannelID, secret: Data, macKey: Data, macName: String) {
        self.relay = relay
        self.channel = channel
        self.secret = secret
        self.macKey = macKey
        self.macName = macName
    }

    /// The code as a link: `espalier://pair#v=1&…`. What it holds is in the
    /// fragment, which isn't part of a request.
    public var url: URL {
        var fields = URLComponents()
        fields.queryItems = [
            URLQueryItem(name: "v", value: String(Self.version)),
            URLQueryItem(name: "r", value: relay.absoluteString),
            URLQueryItem(name: "c", value: channel.description),
            URLQueryItem(name: "s", value: secret.base64URL),
            URLQueryItem(name: "k", value: macKey.base64URL),
            URLQueryItem(name: "n", value: macName),
        ]
        var components = URLComponents()
        components.scheme = "espalier"
        components.host = "pair"
        components.percentEncodedFragment = fields.percentEncodedQuery
        guard let url = components.url else {
            preconditionFailure("A pairing code is always a valid URL")
        }
        return url
    }

    /// Whether a link is a pairing code's, of whatever version.
    public static func isPairingLink(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "espalier" && url.host()?.lowercased() == "pair"
    }

    /// Reads a link; nil when it isn't a pairing code of this version, or
    /// names a relay that isn't encrypted (`isAllowedRelay`).
    public init?(url: URL) {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "espalier", components.host?.lowercased() == "pair",
              let fragment = components.percentEncodedFragment
        else {
            return nil
        }
        var fields = URLComponents()
        fields.percentEncodedQuery = fragment
        func value(_ name: String) -> String? {
            fields.queryItems?.first { $0.name == name }?.value
        }
        guard value("v") == String(Self.version),
              let relay = value("r").flatMap(URL.init(string:)), Self.isAllowedRelay(relay),
              let channel = value("c").flatMap(ChannelID.init),
              let secret = value("s").flatMap(Data.init(base64URL:)), secret.count == 32,
              let macKey = value("k").flatMap(Data.init(base64URL:)), macKey.count == 32,
              let macName = value("n")
        else {
            return nil
        }
        self.init(relay: relay, channel: channel, secret: secret, macKey: macKey, macName: macName)
    }

    /// Whether a relay's address can be used: `https`, or `http` on this
    /// machine, for a relay under development.
    public static func isAllowedRelay(_ url: URL) -> Bool {
        guard let host = url.host(), !host.isEmpty else {
            return false
        }
        switch url.scheme?.lowercased() {
        case "https": return true
        case "http": return ["localhost", "127.0.0.1", "::1", "[::1]"].contains(host.lowercased())
        default: return false
        }
    }
}

/// The Mac's side of a pairing in progress. It lives in memory while the
/// code shows.
public struct PairingInvitation: Sendable {
    /// How long a code works.
    public static let lifetime: TimeInterval = 10 * 60

    public let code: PairingCode
    public let expires: Date
    /// Whether an iPhone has paired with it.
    public private(set) var isUsed = false
    private let privateKey: Curve25519.KeyAgreement.PrivateKey

    public init(relay: URL, macName: String, now: Date) {
        privateKey = Curve25519.KeyAgreement.PrivateKey()
        code = PairingCode(
            relay: relay,
            channel: ChannelID(),
            secret: randomBytes(32),
            macKey: privateKey.publicKey.rawRepresentation,
            macName: macName
        )
        expires = now.addingTimeInterval(Self.lifetime)
    }

    /// The code's channel, where the iPhone's answer comes.
    public var endpoint: RelayEndpoint {
        RelayEndpoint(relay: code.relay, channel: code.channel, token: LinkKeys.pairingToken(code), side: .mac)
    }

    /// Reads an iPhone's answer and makes the pairing with it. Throws for
    /// one that isn't under this code's secret, and once the code is used
    /// or too old. Connect to the pairing's own channel before sending the
    /// welcome, on the code's.
    public mutating func accept(_ frame: Data, now: Date) throws -> (pairing: Pairing, welcome: Data) {
        guard !isUsed, now < expires else {
            throw LinkError.expired
        }
        let hello = try PairingHello.open(frame, secret: code.secret, channel: code.channel)
        let phoneKey = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: hello.phoneKey)
        let shared = try privateKey.sharedSecretFromKeyAgreement(with: phoneKey)
        let pairing = Pairing(
            relay: code.relay,
            root: LinkKeys.root(shared, code: code, phoneKey: hello.phoneKey),
            peerName: hello.phoneName,
            pairedAt: now
        )
        let welcome = try LinkCipher(pairing, side: .mac).seal(JSONEncoder.link.encode(PairingWelcome(macName: code.macName)), as: .welcome)
        isUsed = true
        return (pairing, welcome)
    }
}

/// The iPhone's side of a pairing in progress.
public struct PairingAnswer: Sendable {
    /// The pairing, to keep once the Mac has welcomed it.
    public let pairing: Pairing
    /// The code's channel, where the hello goes and the welcome comes.
    public let endpoint: RelayEndpoint
    /// What to send the Mac.
    public let hello: Data

    public init(to code: PairingCode, phoneName: String, now: Date) throws {
        let privateKey = Curve25519.KeyAgreement.PrivateKey()
        let phoneKey = privateKey.publicKey.rawRepresentation
        let shared = try privateKey.sharedSecretFromKeyAgreement(with: Curve25519.KeyAgreement.PublicKey(rawRepresentation: code.macKey))
        pairing = Pairing(
            relay: code.relay,
            root: LinkKeys.root(shared, code: code, phoneKey: phoneKey),
            peerName: code.macName,
            pairedAt: now
        )
        endpoint = RelayEndpoint(relay: code.relay, channel: code.channel, token: LinkKeys.pairingToken(code), side: .phone)
        hello = try PairingHello(phoneKey: phoneKey, phoneName: phoneName).seal(secret: code.secret, channel: code.channel)
    }

    /// Whether `frame` is the Mac's welcome: proof that it has the same key.
    public func isWelcome(_ frame: Data) -> Bool {
        (try? LinkCipher(pairing, side: .phone).open(frame, as: .welcome)) != nil
    }
}

/// A Mac and an iPhone that know each other, as each keeps it in its
/// Keychain.
public struct Pairing: Sendable, Equatable, Codable, Identifiable {
    public let relay: URL
    public let channel: ChannelID
    /// The relay checks that a connection has it.
    public let relayToken: String
    /// 32 bytes both sides made, that every key comes from.
    public let root: Data
    /// The other device's name.
    public var peerName: String
    public let pairedAt: Date

    public var id: ChannelID { channel }

    init(relay: URL, root: Data, peerName: String, pairedAt: Date) {
        self.relay = relay
        channel = ChannelID(LinkKeys.derive(root, salt: Data(), "channel"))
        relayToken = LinkKeys.derive(root, salt: Data(), "relay").withUnsafeBytes { Data($0) }.base64URL
        self.root = root
        self.peerName = peerName
        self.pairedAt = pairedAt
    }

    /// A name for the relay and Apple to tell something by, the same each
    /// time, that says nothing of what it is.
    public func opaqueName(_ name: String) -> String {
        LinkKeys.derive(root, salt: Data(name.utf8), "name").withUnsafeBytes { Data($0.prefix(16)) }.base64URL
    }
}

/// The iPhone's answer to a code.
struct PairingHello: Codable {
    let phoneKey: Data
    let phoneName: String

    func seal(secret: Data, channel: ChannelID) throws -> Data {
        try ChaChaPoly.seal(JSONEncoder.link.encode(self), using: Self.key(secret, channel), authenticating: channel.data).combined
    }

    static func open(_ frame: Data, secret: Data, channel: ChannelID) throws -> PairingHello {
        let plain = try ChaChaPoly.open(ChaChaPoly.SealedBox(combined: frame), using: key(secret, channel), authenticating: channel.data)
        return try JSONDecoder.link.decode(PairingHello.self, from: plain)
    }

    private static func key(_ secret: Data, _ channel: ChannelID) -> SymmetricKey {
        LinkKeys.derive(secret, salt: channel.data, "pairing hello")
    }
}

struct PairingWelcome: Codable {
    let macName: String
}

enum LinkKeys {
    static func derive(_ secret: Data, salt: Data, _ purpose: String) -> SymmetricKey {
        HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: secret),
            salt: salt,
            info: Data("espalier link 1: \(purpose)".utf8),
            outputByteCount: 32
        )
    }

    /// The token for the channel a code's pairing happens on.
    static func pairingToken(_ code: PairingCode) -> String {
        derive(code.secret, salt: code.channel.data, "relay").withUnsafeBytes { Data($0) }.base64URL
    }

    /// The pairing's root key, bound to the code and both public keys.
    static func root(_ shared: SharedSecret, code: PairingCode, phoneKey: Data) -> Data {
        shared.hkdfDerivedSymmetricKey(
            using: SHA256.self,
            salt: code.secret,
            sharedInfo: Data("espalier link 1: root".utf8) + code.channel.data + code.macKey + phoneKey,
            outputByteCount: 32
        ).withUnsafeBytes { Data($0) }
    }
}

/// `count` bytes from the system's secure generator.
func randomBytes(_ count: Int) -> Data {
    SymmetricKey(size: SymmetricKeySize(bitCount: count * 8)).withUnsafeBytes { Data($0) }
}

extension Data {
    var base64URL: String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    init?(base64URL string: String) {
        var base64 = string.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        base64 += String(repeating: "=", count: (4 - base64.count % 4) % 4)
        self.init(base64Encoded: base64)
    }
}

extension JSONEncoder {
    static var link: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .secondsSince1970
        return encoder
    }
}

extension JSONDecoder {
    static var link: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .secondsSince1970
        return decoder
    }
}
