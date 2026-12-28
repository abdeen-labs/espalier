// A pairing's sealing and opening, off the main actor: messages can be
// megabytes. Frames are made and opened in the order they're asked for.

import EspalierLink
import Foundation

actor LinkCodec {
    private let cipher: LinkCipher
    private var sender: LinkSender
    private var receiver: LinkReceiver

    init(_ pairing: Pairing) {
        cipher = LinkCipher(pairing, side: .phone)
        sender = LinkSender(cipher)
        receiver = LinkReceiver(cipher)
    }

    /// Starts a new run of frames, for a new connection.
    func beginSession() {
        sender = LinkSender(cipher)
    }

    func frames(for message: PhoneMessage) throws -> [Data] {
        try sender.frames(for: message)
    }

    /// Opens a frame; a message once its last piece is here.
    func message(_ frame: Data) throws -> MacMessage? {
        try receiver.receive(MacMessage.self, frame)
    }

    func snapshot(_ sealed: Data) throws -> LinkSnapshot {
        try cipher.open(LinkSnapshot.self, sealed, as: .snapshot)
    }
}
