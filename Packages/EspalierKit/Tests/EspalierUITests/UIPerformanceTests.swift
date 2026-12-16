// Opt-in release-mode benchmarks for EspalierUI hot paths.
//
// Run with:
//     ESPALIER_PERF=1 swift test -c release --filter UIPerformanceTests

import AppKit
@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
@testable import EspalierUI
import Foundation
import GitKit
import Testing
import TestSupport

#if DEBUG
private let isRelease = false
#else
private let isRelease = true
#endif

private let isEnabled = isRelease
    && (ProcessInfo.processInfo.environment["ESPALIER_PERF"] == "1"
        || ProcessInfo.processInfo.environment["ESPALIER_PERF_REPO"] != nil)

private func milliseconds(_ duration: Duration) -> Double {
    Double(duration.components.seconds) * 1_000 + Double(duration.components.attoseconds) / 1e15
}

private func median(_ samples: [Double]) -> Double {
    let sorted = samples.sorted()
    return sorted[sorted.count / 2]
}

private func bench(runs: Int = 7, _ body: () throws -> Void) rethrows -> Double {
    try body()
    var samples: [Double] = []
    for _ in 0..<runs {
        let start = ContinuousClock.now
        try body()
        samples.append(milliseconds(.now - start))
    }
    return median(samples)
}

@Suite("EspalierUI performance benchmarks", .serialized, .enabled(if: isEnabled), .offline) @MainActor
struct UIPerformanceTests {
    @Test("expandWholeTextDiff on 4,000-line file with 150 hunks")
    func expandWholeDiff() throws {
        let totalLines = 4_000
        let newContentLines = (1...totalLines).map { "    let lineValue\($0) = computeSomething(index: \($0), offset: \($0 * 2))" }

        // Build 150 hunks spaced ~25 lines apart, each modifying 1 line with 3 lines of context.
        var hunks: [DiffHunk] = []
        var unifiedIdx = 0
        var lineNum = 10
        while hunks.count < 150 && lineNum + 5 < totalLines {
            let start = lineNum - 3
            let header = DiffHunkHeader(oldStartLine: start, oldLineCount: 7, newStartLine: start, newLineCount: 7)
            let startIdx = unifiedIdx
            var lines: [DiffLine] = [
                DiffLine(text: header.toDiffLineRepresentation(), type: .hunk, originalLineNumber: nil, oldLineNumber: nil, newLineNumber: nil),
            ]
            unifiedIdx += 1
            for l in start..<(lineNum) {
                lines.append(DiffLine(text: " " + newContentLines[l - 1], type: .context, originalLineNumber: unifiedIdx, oldLineNumber: l, newLineNumber: l))
                unifiedIdx += 1
            }
            lines.append(DiffLine(text: "-    let oldValue\(lineNum) = 0", type: .delete, originalLineNumber: unifiedIdx, oldLineNumber: lineNum, newLineNumber: nil))
            unifiedIdx += 1
            lines.append(DiffLine(text: "+" + newContentLines[lineNum - 1], type: .add, originalLineNumber: unifiedIdx, oldLineNumber: nil, newLineNumber: lineNum))
            unifiedIdx += 1
            for l in (lineNum + 1)...(lineNum + 3) {
                lines.append(DiffLine(text: " " + newContentLines[l - 1], type: .context, originalLineNumber: unifiedIdx, oldLineNumber: l, newLineNumber: l))
                unifiedIdx += 1
            }
            let expansion: DiffHunkExpansionType = hunks.isEmpty ? .up : .short
            hunks.append(DiffHunk(header: header, lines: lines, unifiedDiffStart: startIdx, unifiedDiffEnd: unifiedIdx - 1, expansionType: expansion))
            lineNum += 25
        }
        let baseDiff = TextDiff(
            text: getDiffTextFromHunks(hunks),
            hunks: hunks,
            maxLineNumber: totalLines,
            hasHiddenBidiChars: false
        )
        let diffWithDummy = getTextDiffWithBottomDummyHunk(baseDiff, baseDiff.hunks, newContentLines.count, newContentLines.count) ?? baseDiff

        var expandedCount = 0
        let ms = bench(runs: 5) {
            if let expanded = expandWholeTextDiff(diffWithDummy, newContentLines) {
                expandedCount = expanded.hunks.first?.lines.count ?? 0
            }
        }
        #expect(expandedCount > totalLines)
        print(String(format: "BENCH EspalierUI.expandWholeTextDiff(4000lines,150hunks): %.2f ms", ms))

        let dummyMs = bench {
            _ = getTextDiffWithBottomDummyHunk(baseDiff, baseDiff.hunks, newContentLines.count, newContentLines.count)
        }
        print(String(format: "BENCH EspalierUI.getTextDiffWithBottomDummyHunk(150hunks): %.2f ms", dummyMs))
    }

    @Test("DiffFindText build + search on 10,000-line diff")
    func diffFindSearch() {
        var lines: [DiffLine] = [
            DiffLine(text: "@@ -1,10000 +1,10000 @@", type: .hunk, originalLineNumber: nil, oldLineNumber: nil, newLineNumber: nil),
        ]
        lines.reserveCapacity(10_001)
        for i in 1...10_000 {
            lines.append(DiffLine(
                text: "+    func processItem\(i)(value: Int) -> String { return \"item-\\(value)\" }",
                type: .add,
                originalLineNumber: i,
                oldLineNumber: nil,
                newLineNumber: i
            ))
        }
        let hunk = DiffHunk(
            header: DiffHunkHeader(oldStartLine: 1, oldLineCount: 0, newStartLine: 1, newLineCount: 10_000),
            lines: lines,
            unifiedDiffStart: 0,
            unifiedDiffEnd: lines.count - 1,
            expansionType: .none
        )
        let doc = DiffDocument(input: DiffDocumentInput(hunks: [hunk], maxLineNumber: 10_000, isSplit: false))

        let buildMs = bench {
            _ = DiffFindText(doc)
        }
        let findText = DiffFindText(doc)
        var matchCount = 0
        let singleCharMs = bench {
            let res = findText.matches(of: "e", limit: 10_000)
            matchCount = res.matches.count
        }
        #expect(matchCount == 10_000)
        let wordMs = bench {
            let res = findText.matches(of: "processItem", limit: 10_000)
            matchCount = res.matches.count
        }
        #expect(matchCount == 10_000)
        print(String(format: "BENCH EspalierUI.DiffFindText(10000): build %.2f ms, query('e') %.2f ms, query('processItem') %.2f ms", buildMs, singleCharMs, wordMs))
    }

    @Test("LineTextInfo/LineLayout height computation on 5,000 wrapped tab-indented lines")
    func wrappedTabLineHeights() {
        let lines = (0..<5_000).map { i in
            "+\t\tlet configurationValue\(i) = repository.resolveConfigurationValue(forKey: \"setting.number.\(i)\", defaultValue: fallback)"
        }
        let infos = lines.map { LineTextInfo($0, skippingFirstScalar: true, tabSize: 4) }

        var totalVisual = 0
        let ms = bench {
            var count = 0
            for i in 0..<lines.count {
                count += infos[i].visualLineCount(of: lines[i], skippingFirstScalar: true, tabSize: 4, columnsPerLine: 80)
            }
            totalVisual = count
        }
        #expect(totalVisual >= 10_000)
        print(String(format: "BENCH EspalierUI.wrappedTabLineHeights(5000): %.2f ms", ms))
    }

    @Test("BranchColors.of(repository) called 2,000 times with 2,000 branches")
    func branchColorsLookup() async throws {
        try await withIsolatedGitConfig { _ in
            let harness = try AppHarness()
            let app = await harness.loadedApp()
            let repo = try setupEmptyRepository()
            let model = try await harness.addAndSelect(repo, to: app)
            let branches = (0..<2_000).map { i in
                Branch(
                    name: "feature/team-\(i % 25)/branch-\(i)",
                    upstream: nil,
                    tip: BranchTip(sha: String(format: "%040x", i + 1)),
                    type: .local,
                    ref: "refs/heads/feature/team-\(i % 25)/branch-\(i)"
                )
            }
            model.gitState.branches = BranchesSnapshot(
                all: branches,
                defaultBranch: branches.first,
                recent: []
            )

            var lastCount = 0
            let ms = bench(runs: 5) {
                var sum = 0
                for i in 0..<2_000 {
                    let colors = BranchColors.of(model)
                    sum &+= colors.color(of: (name: branches[i].name, isRemote: false), accent: Palette.accent).hash
                }
                lastCount = sum
            }
            #expect(lastCount != 0)
            print(String(format: "BENCH EspalierUI.BranchColors.of(2000x2000): %.2f ms", ms))
            await app.idle()
        }
    }

    @Test("RichText.emojified on 10,000 conventional commits & RichText.attributed on 200 messages")
    func richTextBench() {
        let summaries = (0..<10_000).map { i in
            switch i % 4 {
            case 0: "feat(ui): improve table rendering speed #\(i)"
            case 1: "fix(git): handle detached HEAD during rebase \(i)"
            case 2: "chore: bump dependencies for release \(i)"
            default: "refactor(diff): simplify line layout \(i)"
            }
        }
        var total = 0
        let emojiMs = bench {
            var count = 0
            for s in summaries {
                count &+= RichText.emojified(s).utf8.count
            }
            total = count
        }
        #expect(total > 0)

        let messages = (0..<200).map { i in
            "Fix rendering bug in https://example.com/issue/\(i) when scrolling quickly through commits."
        }
        let attrMs = bench(runs: 5) {
            var count = 0
            for m in messages {
                count &+= RichText.attributed(m, gitHubRepository: nil, underlinesLinks: true).characters.count
            }
            total = count
        }
        #expect(total > 0)
        print(String(format: "BENCH EspalierUI.RichText: emojified(10000) %.2f ms, attributed(200) %.2f ms", emojiMs, attrMs))
    }

    @Test("RelativeTime.abbreviated & RelativeTime.format on 5,000 dates")
    func relativeTimeBench() {
        let now = Date(timeIntervalSince1970: 1_750_000_000)
        let dates = (0..<5_000).map { i in
            now.addingTimeInterval(-Double((i + 10) * 86_400))
        }
        let tz = TimeZone(identifier: "UTC")!
        let formatting = DateTimeFormatting()

        var total = 0
        let abbrevMs = bench {
            var count = 0
            for d in dates {
                count &+= RelativeTime.abbreviated(d, now: now, formatting: formatting, timeZone: tz).utf8.count
            }
            total = count
        }
        let formatMs = bench {
            var count = 0
            for d in dates {
                count &+= RelativeTime.formatDate(d, formatting: formatting, timeZone: tz).utf8.count
            }
            total = count
        }
        #expect(total > 0)
        print(String(format: "BENCH EspalierUI.RelativeTime(5000): abbreviated %.2f ms, format %.2f ms", abbrevMs, formatMs))
    }

    @Test("FileLabelWidths on 5,000 file rows")
    func fileLabelWidthsBench() {
        let font = NSFont.systemFont(ofSize: 13)
        let secondaryFont = NSFont.systemFont(ofSize: 11)
        let rows = (0..<5_000).map { i in
            (name: "RepositoryController\(i).swift", dir: "Packages/EspalierKit/Sources/EspalierUI/Changes/Sub\(i % 50)")
        }

        var sum: CGFloat = 0
        let ms = bench {
            var acc: CGFloat = 0
            for r in rows {
                let natName: CGFloat = 140
                let natDir: CGFloat = 220
                let w = FileLabelWidths.widths(natural: [natName, natDir], room: 400, gap: 6) { index in
                    index == 0
                        ? FileLabelWidths.floor(of: r.name, naturalWidth: natName, font: font)
                        : FileLabelWidths.floor(of: r.dir, naturalWidth: natDir, font: secondaryFont)
                }
                acc += w[0] + w[1]
            }
            sum = acc
        }
        let overflowMs = bench {
            var acc: CGFloat = 0
            for r in rows {
                let natName: CGFloat = 140
                let natDir: CGFloat = 220
                let w = FileLabelWidths.widths(natural: [natName, natDir], room: 260, gap: 6) { index in
                    index == 0
                        ? FileLabelWidths.floor(of: r.name, naturalWidth: natName, font: font)
                        : FileLabelWidths.floor(of: r.dir, naturalWidth: natDir, font: secondaryFont)
                }
                acc += w[0] + w[1]
            }
            sum += acc
        }
        #expect(sum > 0)
        print(String(format: "BENCH EspalierUI.FileLabelWidths(5000): fitting %.2f ms, overflowing %.2f ms", ms, overflowMs))
    }

    @Test("TagRowContent.rows sorting 5,000 tags")
    func tagSortingBench() {
        let tags = (0..<5_000).map { i in
            "v\(i / 500).\((i / 25) % 20).\(i % 25)"
        }.reversed().map { $0 }
        let tagsToPush: Set<String> = ["v9.19.24"]

        var count = 0
        let ms = bench {
            let rows = TagRowContent.rows(tags: tags, tagsToPush: tagsToPush, hasRemote: true, filter: "")
            count = rows.count
        }
        #expect(count == 5_000)
        print(String(format: "BENCH EspalierUI.TagRowContent.rows(5000): %.2f ms", ms))
    }

    @Test("ChangesApplyBenchmark (5,000 files)")
    func changesApplyBench() {
        let res = ChangesApplyBenchmark.measure(fileCount: 5_000, runs: 5)
        #expect(res.isVerified)
        print("BENCH EspalierUI.ChangesApply(5000): first \(ChangesApplyBenchmark.milliseconds(res.firstLayout)) ms, replace \(ChangesApplyBenchmark.milliseconds(res.replace)) ms, inclusion \(ChangesApplyBenchmark.milliseconds(res.inclusionChange)) ms")
    }
}
