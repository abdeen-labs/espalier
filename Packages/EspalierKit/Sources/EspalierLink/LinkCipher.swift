// The encryption between a paired Mac and iPhone: ChaCha20-Poly1305 with a
// key for each direction, each frame bound to its channel and to what it's
// for, so the relay can neither read one nor pass it off as another.

import Compression
import CryptoKit
import Foundation

public enum LinkError: Error, Equatable {
    /// The frame isn't from this pairing, or was changed on the way.
    case unreadable
    /// The frame came before, or out of order.
    case replayed
    /// The pairing code is too old, or an iPhone used it.
    case expired
    /// A message larger than a side accepts.
    case tooLarge
    case notConnected
}

/// The end of a pairing this device is.
public enum LinkSide: String, Sendable {
    case mac, phone

    var other: LinkSide {
        self == .mac ? .phone : .mac
    }
}

/// What a frame is for.
public enum FramePurpose: String, Sendable {
    /// The Mac's answer that ends pairing.
    case welcome
    /// Part of a message to the other side.
    case live
    /// What the relay keeps for while the Mac is away.
    case snapshot
    /// A notification's text, or the Live Activity's.
    case push
}

/// Seals what this side sends and opens what the other sent.
public struct LinkCipher: Sendable {
    private let channel: ChannelID
    private let side: LinkSide
    private let sendKey: SymmetricKey
    private let receiveKey: SymmetricKey

    public init(_ pairing: Pairing, side: LinkSide) {
        channel = pairing.channel
        self.side = side
        sendKey = LinkKeys.derive(pairing.root, salt: pairing.channel.data, "from \(side.rawValue)")
        receiveKey = LinkKeys.derive(pairing.root, salt: pairing.channel.data, "from \(side.other.rawValue)")
    }

    public func seal(_ plain: Data, as purpose: FramePurpose) throws -> Data {
        try ChaChaPoly.seal(plain, using: sendKey, authenticating: context(from: side, purpose)).combined
    }

    public func open(_ frame: Data, as purpose: FramePurpose) throws -> Data {
        do {
            return try ChaChaPoly.open(ChaChaPoly.SealedBox(combined: frame), using: receiveKey, authenticating: context(from: side.other, purpose))
        } catch {
            throw LinkError.unreadable
        }
    }

    private func context(from side: LinkSide, _ purpose: FramePurpose) -> Data {
        Self.context(channel, from: side, purpose)
    }

    fileprivate static func context(_ channel: ChannelID, from side: LinkSide, _ purpose: FramePurpose) -> Data {
        channel.data + Data("\(side.rawValue) \(purpose.rawValue)".utf8)
    }

    // MARK: Whole values

    /// Seals a value in one frame: a snapshot, or a push's text.
    public func seal(_ value: some Encodable, as purpose: FramePurpose) throws -> Data {
        try seal(LinkPacking.pack(value), as: purpose)
    }

    /// Opens a value `seal(_:as:)` sealed on the other side.
    public func open<Value: Decodable>(_ type: Value.Type, _ frame: Data, as purpose: FramePurpose) throws -> Value {
        try LinkPacking.unpack(type, open(frame, as: purpose))
    }
}

/// Opens the Mac's pushes with the key for what the Mac sends, and no more
/// of the pairing: it can't connect to the relay, or seal what an iPhone
/// sends.
public struct PushOpener: Sendable, Equatable, Codable {
    private let channel: ChannelID
    private let key: Data

    public init(_ pairing: Pairing) {
        channel = pairing.channel
        key = LinkKeys.derive(pairing.root, salt: pairing.channel.data, "from \(LinkSide.mac.rawValue)").withUnsafeBytes { Data($0) }
    }

    public func open<Value: Decodable>(_ type: Value.Type, _ frame: Data) throws -> Value {
        let plain: Data
        do {
            plain = try ChaChaPoly.open(
                ChaChaPoly.SealedBox(combined: frame), using: SymmetricKey(data: key), authenticating: LinkCipher.context(channel, from: .mac, .push)
            )
        } catch {
            throw LinkError.unreadable
        }
        return try LinkPacking.unpack(type, plain)
    }
}

/// JSON, compressed.
enum LinkPacking {
    static func pack(_ value: some Encodable) throws -> Data {
        try (JSONEncoder.link.encode(value) as NSData).compressed(using: .zlib) as Data
    }

    static func unpack<Value: Decodable>(_ type: Value.Type, _ data: Data) throws -> Value {
        do {
            return try JSONDecoder.link.decode(type, from: decompress(data))
        } catch let error as LinkError {
            throw error
        } catch {
            throw LinkError.unreadable
        }
    }

    /// The most bytes a message can be once decompressed.
    static let sizeLimit = 128 * 1024 * 1024

    private static func decompress(_ data: Data) throws -> Data {
        var rest = data[...]
        let filter = try InputFilter(.decompress, using: .zlib) { count -> Data? in
            defer { rest = rest.dropFirst(count) }
            return rest.isEmpty ? nil : Data(rest.prefix(count))
        }
        var output = Data()
        while let piece = try filter.readData(ofLength: 64 * 1024) {
            output.append(piece)
            guard output.count <= sizeLimit else {
                throw LinkError.tooLarge
            }
        }
        return output
    }
}

/// Turns messages into sealed frames the relay passes on. A long message
/// goes in several. Frames go to the relay in the order they're made: every
/// frame starts, inside the encryption, with this sender's random ID and a
/// count that only grows, so none can be played back.
public struct LinkSender: Sendable {
    /// The most bytes of a message in one frame.
    static let pieceSize = 256 * 1024

    private let cipher: LinkCipher
    private let session = randomBytes(FrameHeader.sessionSize)
    private var count: UInt64 = 0

    public init(_ cipher: LinkCipher) {
        self.cipher = cipher
    }

    public mutating func frames(for message: some Encodable) throws -> [Data] {
        let packed = try LinkPacking.pack(message)
        let pieces = max(1, (packed.count + Self.pieceSize - 1) / Self.pieceSize)
        guard pieces <= LinkReceiver.pieceLimit else {
            throw LinkError.tooLarge
        }
        let messageID = randomBytes(FrameHeader.messageIDSize)
        return try (0..<pieces).map { index in
            count += 1
            let header = FrameHeader(session: session, count: count, messageID: messageID, index: UInt32(index), pieces: UInt32(pieces))
            let start = packed.startIndex + index * Self.pieceSize
            let end = min(start + Self.pieceSize, packed.endIndex)
            return try cipher.seal(header.data + packed[start..<end], as: .live)
        }
    }
}

/// Puts the frames `LinkSender` made back together, and refuses any that
/// came before. It knows the senders since it was made: a frame from
/// before that could still be played to a new one, so what a message does
/// has to be harmless done twice, and a board older than the last is
/// ignored (`Board.asOf`).
public struct LinkReceiver: Sendable {
    /// The most pieces a message has (32 MB, compressed).
    static let pieceLimit = 128

    /// A message some of whose pieces are here.
    private struct Partial: Sendable {
        let messageID: Data
        let total: UInt32
        var received: UInt32 = 0
        var data = Data()
    }

    private let cipher: LinkCipher
    private var session: Data?
    /// The senders that came before the one now: the other side has a new
    /// one each time it connects.
    private var pastSessions: Set<Data> = []
    private var lastCount: UInt64 = 0
    private var partial: Partial?

    public init(_ cipher: LinkCipher) {
        self.cipher = cipher
    }

    /// Opens a frame; returns the message once its last piece is here.
    public mutating func receive<Message: Decodable>(_ type: Message.Type, _ frame: Data) throws -> Message? {
        let plain = try cipher.open(frame, as: .live)
        guard let header = FrameHeader(plain) else {
            throw LinkError.unreadable
        }
        if header.session != session {
            guard !pastSessions.contains(header.session) else {
                throw LinkError.replayed
            }
            if let session {
                pastSessions.insert(session)
            }
            session = header.session
            lastCount = 0
            partial = nil
        }
        guard header.count > lastCount else {
            throw LinkError.replayed
        }
        lastCount = header.count
        guard header.pieces >= 1, header.pieces <= Self.pieceLimit, header.index < header.pieces else {
            throw LinkError.tooLarge
        }

        let piece = plain.dropFirst(FrameHeader.size)
        if header.pieces == 1 {
            return try LinkPacking.unpack(type, Data(piece))
        }
        if header.index == 0 {
            partial = Partial(messageID: header.messageID, total: header.pieces)
        }
        guard var message = partial, message.messageID == header.messageID, message.received == header.index, message.total == header.pieces else {
            // Pieces of it were lost with an earlier connection.
            partial = nil
            return nil
        }
        message.data.append(piece)
        message.received += 1
        guard message.received == message.total else {
            partial = message
            return nil
        }
        partial = nil
        return try LinkPacking.unpack(type, message.data)
    }
}

/// The start of a live frame, inside the encryption.
private struct FrameHeader {
    static let sessionSize = 16
    static let messageIDSize = 16
    static let size = sessionSize + 8 + messageIDSize + 4 + 4

    let session: Data
    let count: UInt64
    let messageID: Data
    let index: UInt32
    let pieces: UInt32

    init(session: Data, count: UInt64, messageID: Data, index: UInt32, pieces: UInt32) {
        self.session = session
        self.count = count
        self.messageID = messageID
        self.index = index
        self.pieces = pieces
    }

    init?(_ plain: Data) {
        guard plain.count >= Self.size else {
            return nil
        }
        var rest = plain[...]
        func take(_ count: Int) -> Data {
            defer { rest = rest.dropFirst(count) }
            return Data(rest.prefix(count))
        }
        func integer<Value: FixedWidthInteger>(_ data: Data, _: Value.Type) -> Value {
            data.reduce(0) { $0 << 8 | Value($1) }
        }
        session = take(Self.sessionSize)
        count = integer(take(8), UInt64.self)
        messageID = take(Self.messageIDSize)
        index = integer(take(4), UInt32.self)
        pieces = integer(take(4), UInt32.self)
    }

    var data: Data {
        func bytes(_ value: some FixedWidthInteger) -> Data {
            withUnsafeBytes(of: value.bigEndian) { Data($0) }
        }
        return session + bytes(count) + messageID + bytes(index) + bytes(pieces)
    }
}
