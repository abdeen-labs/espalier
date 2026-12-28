// A Mac in this process that a real relay stands between: `-demo relay
// -demo-relay http://localhost:8080` pairs with it, reads some work, and
// unpairs, writing what happens to Documents/relay.txt.

#if DEBUG && os(iOS)
import EspalierLink
import Foundation

final class RelayMac {
    private var invitation: PairingInvitation
    private let data: DemoData
    private var tasks: [Task<Void, Never>] = []
    private var log: [String] = []

    init(relay: URL, data: DemoData) {
        invitation = PairingInvitation(relay: relay, macName: "MacBook Pro", now: data.now)
        self.data = data
    }

    var code: PairingCode { invitation.code }

    func note(_ line: String) {
        log.append(line)
        try? Data(log.joined(separator: "\n").utf8).write(to: .documentsDirectory.appending(component: "relay.txt"))
    }

    /// Waits on the code's channel for the iPhone's answer.
    func start() async {
        let connection = RelayConnection(invitation.endpoint)
        await connection.start()
        tasks.append(Task {
            for await event in connection.events {
                note("code channel: \(Self.name(event))")
                if case .frame(let hello) = event, let (pairing, welcome) = try? invitation.accept(hello, now: .now) {
                    await serve(pairing) {
                        try? await connection.send(welcome)
                    }
                }
            }
        })
        while !log.contains(where: { $0.hasSuffix("connected") }) {
            try? await Task.sleep(for: .milliseconds(50))
        }
    }

    /// Answers the iPhone on the pairing's channel; `welcome` runs once
    /// it's open.
    private func serve(_ pairing: Pairing, welcome: @escaping () async -> Void) async {
        let connection = RelayConnection(RelayEndpoint(pairing, side: .mac))
        await connection.start()
        tasks.append(Task {
            let cipher = LinkCipher(pairing, side: .mac)
            var sender = LinkSender(cipher)
            var receiver = LinkReceiver(cipher)
            for await event in connection.events {
                note("pairing channel: \(Self.name(event))")
                if case .connected = event {
                    await welcome()
                }
                guard case .frame(let frame) = event, let message = try? receiver.receive(PhoneMessage.self, frame) else {
                    continue
                }
                note("iPhone: \(String(describing: message).prefix(60))")
                if let answer = answer(message) {
                    for frame in (try? sender.frames(for: answer)) ?? [] {
                        try? await connection.send(frame)
                    }
                }
            }
            note("pairing channel ended")
        })
    }

    private func answer(_ message: PhoneMessage) -> MacMessage? {
        switch message {
        case .appeared: .board(data.board)
        case .request(let id, .work): .reply(id, .work(data.harborDetail))
        case .request(let id, .diff(_, let file)):
            data.harborFiles.first { $0.id == file }.map { known in
                .reply(id, .diff(FileDiff(file: known.id, contentID: known.contentID, content: data.diff(known))))
            }
        default: nil
        }
    }

    private static func name(_ event: RelayEvent) -> String {
        switch event {
        case .connected: "connected"
        case .frame(let frame): "frame of \(frame.count) bytes"
        default: "\(event)"
        }
    }
}
#endif
