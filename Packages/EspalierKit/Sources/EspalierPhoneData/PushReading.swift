// Opening what a push carries: a notification's text, and the Live
// Activity's content, both sealed for this iPhone's pairing.

import EspalierLink
import Foundation

public enum PushReading {
    /// The key in a notification's payload that has the sealed text.
    public static let sealedKey = "sealed"
    /// The key the notification extension leaves the work to open under.
    public static let workKey = "work"

    /// A notification's text; nil when it can't be read.
    public static func alert(_ userInfo: [AnyHashable: Any], pairing: Pairing?) -> AlertContent? {
        (userInfo[sealedKey] as? String).flatMap { open(AlertContent.self, $0, pairing) }
    }

    /// The Live Activity's content; nil when it can't be read.
    public static func activity(_ sealed: String, pairing: Pairing?) -> EspalierLink.ActivityContent? {
        open(EspalierLink.ActivityContent.self, sealed, pairing)
    }

    /// The work a notification the extension opened is about.
    public static func work(_ userInfo: [AnyHashable: Any]) -> WorkID? {
        (userInfo[workKey] as? String).map(WorkID.init(rawValue:))
    }

    private static func open<Value: Decodable>(_ type: Value.Type, _ sealed: String, _ pairing: Pairing?) -> Value? {
        guard let pairing, let frame = Data(base64Encoded: sealed) else {
            return nil
        }
        return try? LinkCipher(pairing, side: .phone).open(type, frame, as: .push)
    }
}
