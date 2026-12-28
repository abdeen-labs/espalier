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
        (userInfo[sealedKey] as? String).flatMap { open(AlertContent.self, $0, pairing.map(PushOpener.init)) }
    }

    /// The Live Activity's content; nil when it can't be read.
    public static func activity(_ sealed: String, opener: PushOpener?) -> EspalierLink.ActivityContent? {
        open(EspalierLink.ActivityContent.self, sealed, opener)
    }

    /// The work a notification the extension opened is about.
    public static func work(_ userInfo: [AnyHashable: Any]) -> WorkID? {
        (userInfo[workKey] as? String).map(WorkID.init(rawValue:))
    }

    private static func open<Value: Decodable>(_ type: Value.Type, _ sealed: String, _ opener: PushOpener?) -> Value? {
        guard let opener, let frame = Data(base64Encoded: sealed) else {
            return nil
        }
        return try? opener.open(type, frame)
    }
}
