// What the iPhone feature uses from outside: the relay, the Mac's name and
// power, and what only the UI knows (a branch's color, how a diff is drawn).

import CoreGraphics
import EspalierLink
import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import SystemConfiguration

/// The connection to one channel at the relay. The app's is a
/// `RelayConnection`; tests have one in memory.
public protocol RelayLink: Sendable {
    var events: AsyncStream<RelayEvent> { get }
    func start() async
    func stop() async
    func retryNow() async
    func send(_ frame: Data) async throws
    func keepSnapshot(_ sealed: Data) async throws
    func pushAlert(_ sealed: Data, collapse: String) async throws
    func pushActivity(_ event: ActivityEvent, _ sealed: Data) async throws
    func flush() async throws
    func closeChannel() async throws
}

extension RelayConnection: RelayLink {}

/// What the Mac's UI makes of the work, for the iPhone to show the same.
public protocol PhonePresentation: Sendable {
    /// The color of a branch's pill on Home.
    @MainActor func tone(ofBranch name: String) -> BranchTone
    /// What Home tells two repositories with one title apart by.
    @MainActor func owner(of record: RepositoryRecord) -> String
    /// A diff's hunks as the diff view shows them, with the changed parts of
    /// paired lines and syntax color, up to `lineLimit` lines; and how many
    /// lines past that are left out. Without `contents`, no syntax color.
    func hunks(of diff: PhoneDiffText, lineLimit: Int) async -> (hunks: [LinkHunk], omittedLineCount: Int)
}

/// A text file's diff, for `PhonePresentation` to draw.
public struct PhoneDiffText: Sendable {
    public var hunks: [DiffHunk]
    public var maxLineNumber: Int
    public var path: String
    public var oldPath: String
    /// Both sides of the file, for syntax color.
    public var contents: DiffFileContents?

    public init(hunks: [DiffHunk], maxLineNumber: Int, path: String, oldPath: String, contents: DiffFileContents?) {
        self.hunks = hunks
        self.maxLineNumber = maxLineNumber
        self.path = path
        self.oldPath = oldPath
        self.contents = contents
    }
}

/// The iPhone feature's part of `AppEnvironment`.
public struct PhoneEnvironment: Sendable {
    /// The relay new pairings use; nil when this build has none.
    public var relay: URL?
    /// The Mac's name, as the iPhone shows it.
    public var macName: @Sendable () -> String
    public var connect: @Sendable (RelayEndpoint) -> any RelayLink
    public var presentation: any PhonePresentation
    /// Tells of the Mac going to sleep and waking; nil watches nothing.
    public var power: (any PowerMonitor)?
    /// How long ago the user last touched the keyboard, mouse, or trackpad.
    public var timeSinceInput: @Sendable () -> TimeInterval

    public init(
        relay: URL?,
        macName: @escaping @Sendable () -> String,
        connect: @escaping @Sendable (RelayEndpoint) -> any RelayLink,
        presentation: any PhonePresentation,
        power: (any PowerMonitor)? = nil,
        timeSinceInput: @escaping @Sendable () -> TimeInterval = { 0 }
    ) {
        self.relay = relay.flatMap { PairingCode.isAllowedRelay($0) ? $0 : nil }
        self.macName = macName
        self.connect = connect
        self.presentation = presentation
        self.power = power
        self.timeSinceInput = timeSinceInput
    }

    /// Without a relay: nothing can be paired.
    public static let unavailable = PhoneEnvironment(
        relay: nil,
        macName: { "Mac" },
        connect: { RelayConnection($0) },
        presentation: PlainPhonePresentation()
    )

    /// The app's.
    @MainActor
    public static func live(bundle: Bundle, presentation: any PhonePresentation) -> PhoneEnvironment {
        PhoneEnvironment(
            relay: relayURL(bundle: bundle),
            macName: { SCDynamicStoreCopyComputerName(nil, nil) as String? ?? "Mac" },
            connect: { RelayConnection($0) },
            presentation: presentation,
            power: SystemPowerMonitor(),
            timeSinceInput: {
                // Any kind of event: `kCGAnyInputEventType`.
                guard let any = CGEventType(rawValue: ~0) else {
                    return 0
                }
                return CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: any)
            }
        )
    }

    /// The relay in the app's Info.plist (`ESPRelayURL`). A Debug build
    /// takes another from `ESPALIER_RELAY_URL`.
    private static func relayURL(bundle: Bundle) -> URL? {
        let fromEnvironment = BuildConfiguration.isDebug ? ProcessInfo.processInfo.environment["ESPALIER_RELAY_URL"] : nil
        let string = fromEnvironment ?? bundle.object(forInfoDictionaryKey: "ESPRelayURL") as? String
        return string.flatMap { $0.isEmpty ? nil : URL(string: $0) }
    }
}

/// What there is without the UI: one color, the owner's name, and diffs
/// without changed parts or syntax color.
public struct PlainPhonePresentation: PhonePresentation {
    public init() {}

    public func tone(ofBranch name: String) -> BranchTone {
        .blue
    }

    public func owner(of record: RepositoryRecord) -> String {
        record.gitHubRepository?.owner.login ?? POSIXPath.basename(POSIXPath.dirname(record.path))
    }

    public func hunks(of diff: PhoneDiffText, lineLimit: Int) async -> (hunks: [LinkHunk], omittedLineCount: Int) {
        limitedHunks(diff.hunks, lineLimit: lineLimit) { _, line in
            LinkLine(line)
        }
    }
}

/// `hunks` for the iPhone, each line but the headers made by `makeLine`,
/// up to `lineLimit` lines, and how many are left out. `makeLine` gets the
/// line's index among all the hunks' lines, headers included.
public func limitedHunks(
    _ hunks: [DiffHunk],
    lineLimit: Int,
    makeLine: (Int, DiffLine) -> LinkLine
) -> (hunks: [LinkHunk], omittedLineCount: Int) {
    var result: [LinkHunk] = []
    var count = 0
    var omitted = 0
    var index = 0
    for hunk in hunks {
        var header: String?
        var lines: [LinkLine] = []
        for line in hunk.lines {
            defer { index += 1 }
            if line.type == .hunk {
                header = line.text
            } else if count < lineLimit {
                lines.append(makeLine(index, line))
                count += 1
            } else {
                omitted += 1
            }
        }
        if !lines.isEmpty {
            result.append(LinkHunk(header: header ?? "", lines: lines))
        }
    }
    return (result, omitted)
}

extension LinkLine {
    /// A diff's line, without its marker or line ending.
    public init(_ line: DiffLine, changed: [LinkRange] = [], tokens: [LinkToken] = []) {
        var text = line.text.unicodeScalars.dropFirst()
        if text.last == "\r" {
            text.removeLast()
        }
        let string = String(text)
        let length = string.utf16.count
        // The part of a range that's in the text.
        func clamp(_ range: LinkRange) -> LinkRange? {
            let start = min(max(range.location, 0), length)
            let end = min(max(range.location + range.length, start), length)
            return end > start ? LinkRange(location: start, length: end - start) : nil
        }
        let kind: Kind = switch line.type {
        case .add: .added
        case .delete: .deleted
        case .context, .hunk: .context
        }
        self.init(
            kind: kind,
            oldNumber: line.type == .add ? nil : line.oldLineNumber,
            newNumber: line.type == .delete ? nil : line.newLineNumber,
            text: string,
            changed: changed.compactMap(clamp),
            tokens: tokens.compactMap { token in
                clamp(token.range).map { LinkToken(range: $0, kind: token.kind) }
            },
            hasNoTrailingNewline: line.noTrailingNewLine
        )
    }
}
