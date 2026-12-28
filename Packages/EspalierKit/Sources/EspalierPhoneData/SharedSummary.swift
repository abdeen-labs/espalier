// What the widgets show: a small summary of the last board, the look to
// draw it in, and the key to the Live Activity, in files in the app group
// that the app writes and the extensions read. Like the app's cache, it's readable once the iPhone was
// unlocked after a restart.

import EspalierLink
import Foundation

public struct SharedSummary: Sendable, Equatable, Codable {
    /// A piece of work, in Home's order.
    public struct Row: Sendable, Equatable, Codable, Identifiable {
        public var id: WorkID
        public var title: String
        public var head: WorkHead?
        public var state: WorkState
        public var changes: ChangeCounts?

        public init(_ card: WorkCard) {
            id = card.id
            title = card.title
            head = card.head
            state = card.state
            changes = card.changes
        }
    }

    /// The most rows a widget shows.
    public static let rowLimit = 6

    public var macName: String
    public var asOf: Date
    /// Whether the Mac was away when it was written.
    public var isAway: Bool
    public var title: String
    public var subtitle: String
    public var changingCount: Int
    public var needsYouCount: Int
    public var rows: [Row]

    public init(board: Board, macName: String, isAway: Bool) {
        let overview = BoardOverview(board, isAway: isAway, unseenCount: 0)
        self.macName = macName
        asOf = board.asOf
        self.isAway = isAway
        title = overview.title
        subtitle = overview.subtitle
        changingCount = overview.changing.count
        needsYouCount = overview.needsYou.count
        rows = overview.sections.flatMap(\.work).prefix(Self.rowLimit).map(Row.init)
    }
}

/// The app group's folder, where the app leaves what its extensions read.
public struct SharedStore: Sendable {
    /// The group's name, from the bundle's Info.plist, as it differs
    /// between Debug and Release.
    public static let groupKey = "EspalierAppGroup"

    private let directory: URL?

    public init(directory: URL?) {
        self.directory = directory
    }

    /// The app group's; one that keeps nothing where the bundle has none.
    public init() {
        let group = Bundle.main.object(forInfoDictionaryKey: Self.groupKey) as? String
        self.init(directory: group.flatMap { FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: $0) })
    }

    public func summary() -> SharedSummary? {
        read(SharedSummary.self, "summary.json")
    }

    /// Keeps the summary; nil removes it.
    public func setSummary(_ summary: SharedSummary?) {
        write(summary, "summary.json")
    }

    /// What opens the Live Activity's pushes. It's here because iOS keeps an
    /// extension from the Keychain while it draws a Live Activity, though
    /// the simulator doesn't.
    public func pushOpener() -> PushOpener? {
        read(PushOpener.self, Self.pushOpenerName)
    }

    /// Keeps it out of backups, as the pairing is; nil removes it.
    public func setPushOpener(_ opener: PushOpener?) {
        write(opener, Self.pushOpenerName)
        guard opener != nil, var file = directory?.appending(component: Self.pushOpenerName) else {
            return
        }
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? file.setResourceValues(values)
    }

    private static let pushOpenerName = "push-key.json"

    /// The names of the palette and background tint the app draws in.
    public func look() -> SharedLook? {
        read(SharedLook.self, "look.json")
    }

    public func setLook(_ look: SharedLook?) {
        write(look, "look.json")
    }

    private func read<Value: Decodable>(_ type: Value.Type, _ name: String) -> Value? {
        guard let directory, let data = try? Data(contentsOf: directory.appending(component: name)) else {
            return nil
        }
        return try? JSONDecoder().decode(type, from: data)
    }

    private func write(_ value: (some Encodable)?, _ name: String) {
        guard let file = directory?.appending(component: name) else {
            return
        }
        if let value, let data = try? JSONEncoder().encode(value) {
            try? data.write(to: file, options: .protectedUntilFirstUnlock)
        } else {
            try? FileManager.default.removeItem(at: file)
        }
    }
}

/// The look's names, as the app and its extensions pass them.
public struct SharedLook: Sendable, Equatable, Codable {
    public var palette: String
    public var background: String

    public init(palette: String, background: String) {
        self.palette = palette
        self.background = background
    }
}

extension Data.WritingOptions {
    /// Written whole, and readable from the first unlock after a restart.
    public static var protectedUntilFirstUnlock: Data.WritingOptions {
        #if os(iOS)
        [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
        #else
        [.atomic]
        #endif
    }
}
