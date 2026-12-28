// The Live Activity of work changing on the Mac. The relay starts, updates,
// and ends it, naming this type: the name is part of what it sends.

#if os(iOS)
import ActivityKit

public struct WorkActivityAttributes: ActivityAttributes {
    /// An `ActivityContent`, sealed, in base64: the widget opens it as it
    /// draws.
    public struct ContentState: Codable, Hashable, Sendable {
        public var sealed: String

        public init(sealed: String) {
            self.sealed = sealed
        }
    }

    public init() {}
}
#endif
