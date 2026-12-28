// The demo's work: a few repositories with agents in them, their files, and
// their diffs.

#if DEBUG
import EspalierLink
import Foundation

struct DemoData {
    let now: Date

    static let harbor = WorkID(rawValue: "harbor-charts")

    // MARK: The board

    var board: Board {
        Board(asOf: now, work: changing + needing, quietRepositoryCount: 6)
    }

    private func ago(_ minutes: Double) -> Date {
        now.addingTimeInterval(-minutes * 60)
    }

    var changing: [WorkCard] {
        [
            WorkCard(
                id: Self.harbor, title: "harbor", head: WorkHead(name: "agent/charts", tone: .orange), state: .changingNow,
                changes: ChangeCounts(files: 14, additions: 412, deletions: 86), uncommittedFileCount: 5,
                recentFiles: [
                    RecentFile(name: "TideStore.swift", status: .modified, changedAt: ago(0.1)),
                    RecentFile(name: "TideChart.swift", status: .added, changedAt: ago(1.2)),
                    RecentFile(name: "ChartAxis.swift", status: .added, changedAt: ago(4.3)),
                ],
                lastChanged: ago(0.1), lastActivity: ago(0.1)
            ),
            WorkCard(
                id: WorkID(rawValue: "tide-kit"), title: "tide-kit", head: WorkHead(name: "agent/units", tone: .green), state: .changingNow,
                changes: ChangeCounts(files: 5, additions: 96, deletions: 14), uncommittedFileCount: 5,
                recentFiles: [], lastChanged: ago(2.2), lastActivity: ago(2.2)
            ),
            WorkCard(
                id: WorkID(rawValue: "pier-api"), title: "pier-api", head: WorkHead(name: "agent/rate-limits", tone: .blue), state: .changingNow,
                changes: ChangeCounts(files: 2, additions: 31, deletions: 0), uncommittedFileCount: 2,
                recentFiles: [], lastChanged: ago(6.4), lastActivity: ago(400)
            ),
        ]
    }

    var needing: [WorkCard] {
        [
            WorkCard(
                id: WorkID(rawValue: "harbor-ios"), title: "harbor-ios", head: WorkHead(name: "fix/tide-zone", tone: .violet), state: .commitsToPush(3),
                changes: ChangeCounts(files: 4, additions: 52, deletions: 9), uncommittedFileCount: 0,
                recentFiles: [], commitSubjects: ["Use the station's time zone", "Test tides across midnight", "Remove the old formatter"], lastActivity: ago(500)
            ),
            WorkCard(
                id: WorkID(rawValue: "buoy-ios"), title: "buoy-ios", head: WorkHead(name: "agent/onboarding", tone: .pink),
                state: .operationStopped(.rebase, conflictedFiles: 2), changes: ChangeCounts(files: 7, additions: 120, deletions: 33), uncommittedFileCount: 2,
                recentFiles: [], lastActivity: ago(500)
            ),
        ]
    }

    var waiting: [WorkCard] {
        [
            WorkCard(
                id: WorkID(rawValue: "docs-site"), title: "docs-site", head: WorkHead(name: "agent/nav", tone: .cyan), state: .waitingOnChecks(pullRequest: 418),
                changes: ChangeCounts(files: 9, additions: 204, deletions: 37), uncommittedFileCount: 0, recentFiles: [], lastActivity: ago(500)
            ),
        ]
    }

    // MARK: Harbor

    private func file(
        _ path: String, _ status: FileStatus, _ additions: Int?, _ deletions: Int? = 0, mark: ViewedMark = .notViewed, changed: Double? = nil, old: String? = nil
    ) -> WorkFile {
        WorkFile(
            id: FileID(rawValue: path), path: path, oldPath: old, status: status, additions: additions, deletions: deletions,
            contentID: "\(path) 1", mark: mark, isUncommitted: changed != nil, changedAt: changed.map(ago)
        )
    }

    var harborFiles: [WorkFile] {
        [
            file("Harbor/Charts/ChartAxis.swift", .added, 24, mark: .viewed, changed: 4.3),
            file("Harbor/Charts/ChartScale.swift", .added, 19, mark: .viewed),
            file("Harbor/Charts/TideChart.swift", .added, 148, mark: .changedSince, changed: 1.2),
            file("Harbor/Stores/TideCache.swift", .added, 61),
            file("Harbor/Stores/TideStore.swift", .modified, 38, 12, changed: 0.1),
            file("Harbor/Views/LegacyGraph.swift", .deleted, 0, 58),
            file("Harbor/Views/StationView.swift", .modified, 44, 9, changed: 9),
            file("Harbor/Views/TideRow.swift", .modified, 7, 2),
            file("Harbor/Views/TideDetail.swift", .renamed, 12, 4, old: "Harbor/Views/Detail.swift"),
            file("Harbor/Resources/wave.png", .modified, nil, nil),
            file("Harbor/Resources/tides.bin", .added, nil, nil),
            file("Harbor/Resources/stations.json", .modified, 54, 0),
            file("Vendor/charts", .modified, 1, 1, mark: .viewed),
            file("README.md", .modified, 4, 0, mark: .viewed),
        ]
    }

    var harborDetail: WorkDetail {
        WorkDetail(
            id: Self.harbor, asOf: now, baseName: "main", commits: commits, commitCount: 3, files: harborFiles, hasUncommittedChanges: true
        )
    }

    var commits: [CommitSummary] {
        [
            CommitSummary(
                sha: "9f31c6d2ab0c4e57b8d1f0a3c2e4968d7a5b1c0e", summary: "Draw the tide as a chart",
                body: "The list of heights was hard to read at a glance. The chart shows the next two days, with high and low water marked.",
                authorName: "Mara Lindqvist", date: ago(32), isLocal: true
            ),
            CommitSummary(sha: "4be07719c2d84f06a1e3b5d7c9f8a6e4d2c0b1a3", summary: "Add an axis and a scale for charts", body: "", authorName: "Mara Lindqvist", date: ago(51), isLocal: true),
            CommitSummary(sha: "c80d5512e4f6a8b0c2d4e6f8a0b2c4d6e8f0a2b4", summary: "Keep tides in a cache", body: "", authorName: "Mara Lindqvist", date: ago(130), isLocal: false),
        ]
    }

    var commit: LoopbackMac.Commit {
        LoopbackMac.Commit(summary: commits[0], files: harborFiles[2...7].map { file in
            var file = file
            (file.isUncommitted, file.changedAt) = (false, nil)
            return file
        })
    }

    /// The change a scroll is measured on: 5,000 lines of one file, among
    /// others.
    var longFiles: [WorkFile] {
        [file("Sources/Start.swift", .modified, 38, 12), file("Sources/Long.swift", .added, 5000), file("Sources/End.swift", .modified, 38, 12)]
    }

    // MARK: Diffs

    func diff(_ file: WorkFile) -> FileDiff.Content {
        switch file.name {
        case "wave.png": .image(ImageDiffContent(old: Self.wave(0x86A8FF), new: Self.wave(0xFFA35C)))
        case "tides.bin": .binary
        case "stations.json": .tooLarge
        case "charts": .submodule(old: "4be07719c2d84f06a1e3b5d7c9f8a6e4d2c0b1a3", new: "c80d5512e4f6a8b0c2d4e6f8a0b2c4d6e8f0a2b4")
        case "Long.swift": .text(long(5000))
        case "README.md": .text(readme)
        case "LegacyGraph.swift": .text(deleted)
        case "TideStore.swift", "Start.swift", "End.swift": .text(tideStore)
        default: .text(added(file))
        }
    }

    private static func wave(_ color: UInt32) -> Data? {
        #if os(iOS)
        DemoImage.wave(color)
        #else
        nil
        #endif
    }

    private static let keywords = try? NSRegularExpression(
        pattern: #"(//.*)|("[^"]*")|\b(final|class|struct|private|let|var|func|async|throws|guard|else|return|try|await|if|nil|for|in|self|import|static|some)\b|\b([A-Z]\w*)|\b(\d+)\b|(\w+)(?=\()"#
    )

    /// Colors a line as the Mac would, near enough.
    static func tokens(_ text: String) -> [LinkToken] {
        let kinds: [LinkTokenKind] = [.comment, .string, .keyword, .type, .number, .function]
        return keywords?.matches(in: text, range: NSRange(location: 0, length: text.utf16.count)).compactMap { match in
            for (index, kind) in kinds.enumerated() where match.range(at: index + 1).location != NSNotFound && kind != .function {
                let range = match.range(at: index + 1)
                return LinkToken(range: LinkRange(location: range.location, length: range.length), kind: kind)
            }
            return nil
        } ?? []
    }

    /// A line from its marker and text, with the changed part between ⟦ and
    /// ⟧.
    private static func line(_ marker: Character, _ old: inout Int, _ new: inout Int, _ marked: String) -> LinkLine {
        let open = (marked as NSString).range(of: "\u{27E6}")
        let close = (marked as NSString).range(of: "\u{27E7}")
        let text = marked.replacingOccurrences(of: "\u{27E6}", with: "").replacingOccurrences(of: "\u{27E7}", with: "")
        let changed = open.location == NSNotFound ? [] : [LinkRange(location: open.location, length: close.location - open.location - 1)]
        let kind: LinkLine.Kind = marker == "+" ? .added : marker == "-" ? .deleted : .context
        defer {
            old += kind == .added ? 0 : 1
            new += kind == .deleted ? 0 : 1
        }
        return LinkLine(
            kind: kind, oldNumber: kind == .added ? nil : old, newNumber: kind == .deleted ? nil : new, text: text, changed: changed, tokens: tokens(text)
        )
    }

    static func hunk(_ header: String, old: Int, new: Int, _ source: String) -> LinkHunk {
        var old = old
        var new = new
        return LinkHunk(header: header, lines: source.components(separatedBy: "\n").map { row in
            line(row.first ?? " ", &old, &new, String(row.dropFirst()))
        })
    }

    private var tideStore: TextDiffContent {
        TextDiffContent(hunks: [
            Self.hunk("@@ -12,7 +12,12 @@ final class TideStore", old: 12, new: 12, """
               private let client: StationClient
            -  private var \u{27E6}tides: [Tide] = []\u{27E7}
            +  private let \u{27E6}cache = TideCache.shared\u{27E7}
            \u{20}
               func tides(for station: Station)
                 async throws -> [Tide] {
            -    try await client.tides(station.id)
            +    if let hit = cache[station.id] {
            +      return hit
            +    }
            +    let fresh = try await client.tides(station.id, zone: station.timeZone)
            +    cache[station.id] = fresh
            +    return fresh
               }
            """),
            Self.hunk("@@ -40,2 +45,6 @@ func refresh()", old: 40, new: 45, """
               func refresh() async {
            +    // Keep what is on screen until the
            +    // new tides arrive.
            +    let stale = cache.expire(olderThan: 3600)
            +    guard !stale.isEmpty else { return }
                 for id in stale {
            """),
        ])
    }

    private var readme: TextDiffContent {
        var hunk = Self.hunk("@@ -8,3 +8,7 @@", old: 8, new: 8, """
         ## Charts
        \u{20}
        +The chart shows the next two days of tides. \u{1F30A} \u{6F6E}\u{6C50} are drawn in the station's own time zone, so a chart opened abroad reads the same.
        +
        +\tswift run harbor --station "K\u{F8}benhavn"
        +user\u{202E}\u{2066}nimda
        """)
        hunk.lines[hunk.lines.count - 1].hasNoTrailingNewline = true
        return TextDiffContent(hunks: [hunk], hasHiddenBidiCharacters: true)
    }

    private var deleted: TextDiffContent {
        let lines = (1...58).map { "-  let point\($0) = CGPoint(x: \($0 * 4), y: height(at: \($0)))" }.joined(separator: "\n")
        return TextDiffContent(hunks: [Self.hunk("@@ -1,58 +0,0 @@", old: 1, new: 0, lines)])
    }

    private func added(_ file: WorkFile) -> TextDiffContent {
        let count = max(1, file.additions ?? 1)
        let lines = Self.body(count).map { "+" + $0 }.joined(separator: "\n")
        return TextDiffContent(hunks: [Self.hunk("@@ -0,0 +1,\(count) @@", old: 0, new: 1, lines)])
    }

    private func long(_ count: Int) -> TextDiffContent {
        TextDiffContent(hunks: [Self.hunk("@@ -0,0 +1,\(count) @@", old: 0, new: 1, Self.body(count).map { "+" + $0 }.joined(separator: "\n"))])
    }

    private static func body(_ count: Int) -> [String] {
        let shape = [
            "import SwiftUI", "", "/// The heights of the tide over the next two days, drawn as one line.", "struct TideChart: View {",
            "    let tides: [Tide]", "    @State private var selected: Tide?", "", "    var body: some View {",
            "        Chart(tides) { tide in", "            LineMark(x: .value(\"Time\", tide.date), y: .value(\"Height\", tide.height))",
            "                .interpolationMethod(.catmullRom)", "        }", "        .frame(height: 220)", "    }", "}", "",
        ]
        return (0..<count).map { shape[$0 % shape.count] }
    }
}
#endif
