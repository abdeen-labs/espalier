// The pairing with the Mac, in the Keychain, and the channels of ended ones
// that are still to be closed. The app and its extensions
// share the item through their one keychain access group, which is where a
// new item goes and every search looks, so it isn't named here. It can be
// read once the iPhone was unlocked after a restart, as a notification can
// come while it's locked, and it never leaves the device.

import EspalierLink
import Foundation
import Security

/// Where the pairing is kept.
public protocol PairingStoring: Sendable {
    /// The pairing; nil when there's certainly none. Throws when it can't be
    /// read now, as before the first unlock after a restart.
    func find() throws -> Pairing?
    func save(_ pairing: Pairing) throws
    func remove()
    /// The channels of ended pairings that the relay hasn't closed yet.
    func closings() -> [ChannelClosing]
    func setClosings(_ closings: [ChannelClosing])
}

extension PairingStoring {
    /// The pairing; nil when there's none, or it can't be read now.
    public func load() -> Pairing? {
        try? find()
    }
}

/// What it takes to close an ended pairing's channel, and nothing more: it
/// can't read what the pairing's Mac sent.
public struct ChannelClosing: Sendable, Equatable, Codable {
    private let relay: URL
    private let channel: ChannelID
    private let token: String

    public init(_ pairing: Pairing) {
        relay = pairing.relay
        channel = pairing.channel
        token = pairing.relayToken
    }

    public var endpoint: RelayEndpoint {
        RelayEndpoint(relay: relay, channel: channel, token: token, side: .phone)
    }
}

/// The pairing in the Keychain.
public struct KeychainPairingStore: PairingStoring {
    /// A Keychain call failed.
    public struct Failure: Error, Equatable {
        public let status: OSStatus

        public init(status: OSStatus) {
            self.status = status
        }
    }

    private let service: String

    public init(service: String = "dev.abdeen.espalier.pairing") {
        self.service = service
    }

    private func query(_ account: String) -> [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
            kSecUseDataProtectionKeychain: true,
        ]
    }

    private func read<Value: Decodable>(_ type: Value.Type, _ account: String) throws -> Value? {
        var query = query(account)
        query[kSecReturnData] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status != errSecItemNotFound else {
            return nil
        }
        guard status == errSecSuccess, let data = result as? Data else {
            throw Failure(status: status)
        }
        return try JSONDecoder().decode(type, from: data)
    }

    private func write(_ value: some Encodable, _ account: String) throws {
        let data = try JSONEncoder().encode(value)
        delete(account)
        var item = query(account)
        item[kSecValueData] = data
        item[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(item as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw Failure(status: status)
        }
    }

    private func delete(_ account: String) {
        SecItemDelete(query(account) as CFDictionary)
    }

    public func find() throws -> Pairing? {
        try read(Pairing.self, Self.pairingAccount)
    }

    public func save(_ pairing: Pairing) throws {
        try write(pairing, Self.pairingAccount)
    }

    public func remove() {
        delete(Self.pairingAccount)
    }

    public func closings() -> [ChannelClosing] {
        (try? read([ChannelClosing].self, Self.closingsAccount)) ?? []
    }

    public func setClosings(_ closings: [ChannelClosing]) {
        if closings.isEmpty {
            delete(Self.closingsAccount)
        } else {
            try? write(closings, Self.closingsAccount)
        }
    }

    private static let pairingAccount = "mac"
    private static let closingsAccount = "closings"
}
