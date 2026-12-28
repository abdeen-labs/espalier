import CryptoKit
import Foundation
import Testing
@testable import EspalierLink

/// A Mac and an iPhone, paired.
struct PairedDevices {
    let mac: Pairing
    let phone: Pairing

    init(now: Date = Date(timeIntervalSince1970: 1_000)) throws {
        var invitation = PairingInvitation(relay: try #require(URL(string: "https://relay.example.com")), macName: "MacBook Pro", now: now)
        let code = try #require(PairingCode(url: invitation.code.url))
        let answer = try PairingAnswer(to: code, phoneName: "iPhone", now: now)
        let accepted = try invitation.accept(answer.hello, now: now)
        #expect(answer.isWelcome(accepted.welcome))
        mac = accepted.pairing
        phone = answer.pairing
    }
}

@Suite("Pairing")
struct PairingTests {
    private let now = Date(timeIntervalSince1970: 1_000)
    private let relay = URL(string: "https://relay.example.com/espalier")!

    @Test("both sides make the same keys, and know each other's names")
    func pairs() throws {
        let devices = try PairedDevices()
        #expect(devices.mac.root == devices.phone.root)
        #expect(devices.mac.relayToken == devices.phone.relayToken)
        #expect(devices.mac.channel == devices.phone.channel)
        #expect(devices.mac.peerName == "iPhone")
        #expect(devices.phone.peerName == "MacBook Pro")
    }

    @Test("a code survives its link, whatever the Mac's name")
    func codeRoundTrip() throws {
        let code = PairingInvitation(relay: relay, macName: "Zoë's Mac & más #1 = 100%+", now: now).code
        #expect(PairingCode(url: code.url) == code)
    }

    @Test("a code's secrets are only in the link's fragment")
    func codeIsInFragment() {
        let url = PairingInvitation(relay: relay, macName: "Mac", now: now).code.url
        #expect(url.query() == nil)
        #expect(url.fragment() != nil)
    }

    @Test("a link to a relay that isn't encrypted isn't a code", arguments: [
        "http://relay.example.com", "ws://relay.example.com", "file:///etc/passwd", "https://", "http://localhost.example.com",
    ])
    func refusesPlainRelay(address: String) throws {
        let code = PairingInvitation(relay: relay, macName: "Mac", now: now).code
        var components = URLComponents()
        components.scheme = "espalier"
        components.host = "pair"
        let escaped = try #require(address.addingPercentEncoding(withAllowedCharacters: .alphanumerics))
        let original = try #require(relay.absoluteString.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed))
        let fragment = try #require(code.url.fragment(percentEncoded: true))
        #expect(fragment.contains("r=\(original)&"))
        components.percentEncodedFragment = fragment.replacing("r=\(original)&", with: "r=\(escaped)&")
        #expect(PairingCode(url: try #require(components.url)) == nil)
    }

    @Test("an iPhone that didn't see the code can't pair")
    func wrongSecret() throws {
        var invitation = PairingInvitation(relay: relay, macName: "Mac", now: now)
        let guess = PairingCode(relay: relay, channel: invitation.code.channel, secret: randomBytes(32), macKey: invitation.code.macKey, macName: "Mac")
        let answer = try PairingAnswer(to: guess, phoneName: "iPhone", now: now)
        #expect(throws: (any Error).self) {
            try invitation.accept(answer.hello, now: now)
        }
    }

    @Test("a code stops working after its lifetime")
    func expires() throws {
        var invitation = PairingInvitation(relay: relay, macName: "Mac", now: now)
        let answer = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: now)
        #expect(throws: LinkError.expired) {
            try invitation.accept(answer.hello, now: now.addingTimeInterval(PairingInvitation.lifetime))
        }
    }

    @Test("a code pairs one iPhone")
    func singleUse() throws {
        var invitation = PairingInvitation(relay: relay, macName: "Mac", now: now)
        _ = try invitation.accept(PairingAnswer(to: invitation.code, phoneName: "First", now: now).hello, now: now)
        let second = try PairingAnswer(to: invitation.code, phoneName: "Second", now: now)
        #expect(throws: LinkError.expired) {
            try invitation.accept(second.hello, now: now)
        }
    }

    @Test("the pairing leaves the channel the code names")
    func leavesTheCodesChannel() throws {
        var invitation = PairingInvitation(relay: relay, macName: "Mac", now: now)
        let answer = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: now)
        #expect(answer.endpoint.channel == invitation.endpoint.channel)
        #expect(answer.endpoint.token == invitation.endpoint.token)
        let pairing = try invitation.accept(answer.hello, now: now).pairing
        #expect(pairing.channel != invitation.endpoint.channel)
        #expect(pairing.relayToken != invitation.endpoint.token)
    }

    @Test("the code and the relay's traffic don't give the key away")
    func codeIsNotTheKey() throws {
        var invitation = PairingInvitation(relay: relay, macName: "Mac", now: now)
        let answer = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: now)
        let accepted = try invitation.accept(answer.hello, now: now)
        // Someone with the code and the hello, but neither private key.
        let eavesdropper = try PairingAnswer(to: invitation.code, phoneName: "iPhone", now: now)
        #expect(!eavesdropper.isWelcome(accepted.welcome))
        #expect(eavesdropper.pairing.root != accepted.pairing.root)
    }

    @Test("a pairing survives being kept")
    func storage() throws {
        let pairing = try PairedDevices().mac
        #expect(try JSONDecoder().decode(Pairing.self, from: JSONEncoder().encode(pairing)) == pairing)
    }
}
