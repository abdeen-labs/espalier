import Foundation
import Testing
@testable import EspalierLink

@Suite("Encryption")
struct LinkCipherTests {
    private let devices: PairedDevices

    init() throws {
        devices = try PairedDevices()
    }

    private var macCipher: LinkCipher { LinkCipher(devices.mac, side: .mac) }
    private var phoneCipher: LinkCipher { LinkCipher(devices.phone, side: .phone) }

    /// Text that doesn't compress to nothing.
    private func noise(_ bytes: Int) -> String {
        randomBytes(bytes).base64EncodedString()
    }

    private func work(_ body: String) -> MacMessage {
        .work(WorkDetail(
            id: WorkID(rawValue: "w"), asOf: Date(timeIntervalSince1970: 5), baseName: "main",
            commits: [CommitSummary(sha: "a", summary: "s", body: body, authorName: "n", date: Date(timeIntervalSince1970: 4), isLocal: true)],
            commitCount: 1, files: [], hasUncommittedChanges: false
        ))
    }

    @Test("a message reaches the other side, in one frame or many", arguments: [10, 300_000, 3_000_000])
    func messages(size: Int) throws {
        var sender = LinkSender(macCipher)
        var receiver = LinkReceiver(phoneCipher)
        let message = work(noise(size))
        let frames = try sender.frames(for: message)
        #expect((frames.count > 1) == (size > LinkSender.pieceSize))
        let received = try frames.compactMap { try receiver.receive(MacMessage.self, $0) }
        #expect(received == [message])
    }

    @Test("a frame can't be played back, in its session or after it")
    func replays() throws {
        var first = LinkSender(phoneCipher)
        var second = LinkSender(phoneCipher)
        var receiver = LinkReceiver(macCipher)
        let old = try first.frames(for: PhoneMessage.appeared)[0]
        #expect(try receiver.receive(PhoneMessage.self, old) == .appeared)
        #expect(throws: LinkError.replayed) {
            try receiver.receive(PhoneMessage.self, old)
        }
        #expect(try receiver.receive(PhoneMessage.self, second.frames(for: PhoneMessage.unpaired)[0]) == .unpaired)
        let late = try first.frames(for: PhoneMessage.appeared)[0]
        #expect(throws: LinkError.replayed) {
            try receiver.receive(PhoneMessage.self, late)
        }
    }

    @Test("a message whose start was lost is dropped, and the next one reads")
    func lostStart() throws {
        var sender = LinkSender(macCipher)
        var receiver = LinkReceiver(phoneCipher)
        for frame in try sender.frames(for: work(noise(600_000))).dropFirst() {
            #expect(try receiver.receive(MacMessage.self, frame) == nil)
        }
        #expect(try receiver.receive(MacMessage.self, sender.frames(for: MacMessage.unpaired)[0]) == .unpaired)
    }

    @Test("the relay can't change a frame, or pass it off as another")
    func tampering() throws {
        let sealed = try macCipher.seal(Data("hello".utf8), as: .snapshot)
        #expect(try phoneCipher.open(sealed, as: .snapshot) == Data("hello".utf8))
        // For something else, and back to its sender.
        #expect(throws: LinkError.unreadable) { try phoneCipher.open(sealed, as: .live) }
        #expect(throws: LinkError.unreadable) { try macCipher.open(sealed, as: .snapshot) }
        var changed = sealed
        changed[changed.count - 20] ^= 1
        #expect(throws: LinkError.unreadable) { try phoneCipher.open(changed, as: .snapshot) }
        #expect(throws: LinkError.unreadable) { try phoneCipher.open(Data(), as: .snapshot) }
        // From another pairing.
        let stranger = LinkCipher(try PairedDevices().phone, side: .phone)
        #expect(throws: LinkError.unreadable) { try stranger.open(sealed, as: .snapshot) }
    }

    @Test("a message that decompresses to too much is refused")
    func decompressionLimit() throws {
        let zeros = try (Data(count: LinkPacking.sizeLimit + 1) as NSData).compressed(using: .zlib) as Data
        #expect(throws: LinkError.tooLarge) {
            try LinkPacking.unpack(MacMessage.self, zeros)
        }
    }

    /// The iPhone keeps it where the rest of the pairing isn't.
    @Test("the key to pushes opens nothing else, and nothing else opens a push")
    func pushKey() throws {
        let key = PushKey(devices.phone)
        let content = AlertContent(title: "harbor", body: "main", work: WorkID(rawValue: "harbor"))
        let push = try PushKey(devices.mac).seal(content)
        #expect(try key.open(AlertContent.self, push) == content)
        for purpose in [FramePurpose.live, .snapshot, .welcome] {
            #expect(throws: LinkError.unreadable) { try key.open(AlertContent.self, macCipher.seal(content, as: purpose)) }
            #expect(throws: LinkError.unreadable) { try phoneCipher.open(AlertContent.self, push, as: purpose) }
        }
        #expect(throws: LinkError.unreadable) { try PushKey(PairedDevices().phone).open(AlertContent.self, push) }
    }

    @Test("a full Live Activity fits a push")
    func activityFits() throws {
        let name = "a-long-repository-name-that-goes-on"
        let rows = (0..<ActivityContent.rowLimit).map { index in
            ActivityContent.Row(
                id: WorkID(rawValue: noise(32)),
                title: "\(name)-\(index)",
                head: WorkHead(name: "agent/\(noise(60))", tone: .orange),
                changes: ChangeCounts(files: 1_234, additions: 123_456, deletions: 98_765)
            )
        }
        let content = ActivityContent(asOf: Date(), macName: "MacBook Pro", changingCount: 12, rows: rows)
        let sealed = try PushKey(devices.mac).seal(content)
        #expect(sealed.base64EncodedString().count < 3_000)
        #expect(try PushKey(devices.phone).open(ActivityContent.self, sealed).rows == rows)
    }
}
