// Opt-in release-mode benchmarks for GitKit hot paths.
//
// Run with:
//     ESPALIER_PERF=1 swift test -c release --filter GitKitPerformanceTests

import EspalierSupport
import Foundation
@testable import GitKit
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

private func benchAsync(runs: Int = 5, _ body: () async throws -> Void) async rethrows -> Double {
    try await body()
    var samples: [Double] = []
    for _ in 0..<runs {
        let start = ContinuousClock.now
        try await body()
        samples.append(milliseconds(.now - start))
    }
    return median(samples)
}

@Suite("GitKit performance benchmarks", .serialized, .enabled(if: isEnabled))
struct GitKitPerformanceTests {
    private enum RefField: Hashable, Sendable {
        case fullName, shortName, upstream, sha, symref
    }

    @Test("ForEachRefParser on 5,000 branches")
    func forEachRefParser() throws {
        let parser = createForEachRefParser([
            .fullName: "%(refname)",
            .shortName: "%(refname:short)",
            .upstream: "%(upstream:short)",
            .sha: "%(objectname)",
            .symref: "%(symref)",
        ] as KeyValuePairs<RefField, String>)

        var output = ""
        output.reserveCapacity(5_000 * 140)
        for i in 0..<5_000 {
            let sha = String(format: "%040x", i + 1)
            output += "\0refs/heads/feature/team-\(i % 20)/branch-\(i)\0feature/team-\(i % 20)/branch-\(i)\0origin/feature/team-\(i % 20)/branch-\(i)\0\(sha)\0\0\n"
        }

        var count = 0
        let ms = try bench {
            let records = try parser.parse(output)
            count = records.count
        }
        #expect(count == 5_000)
        print(String(format: "BENCH GitKit.ForEachRefParser(5000): %.2f ms", ms))
    }

    @Test("CommitIdentity.parseIdentity on 10,000 identities")
    func commitIdentityParsing() throws {
        let samples = (0..<10_000).map { i in
            "Developer User \(i) <dev\(i)@example.com> \(1_700_000_000 + i * 60) +0200"
        }
        var total = 0
        let ms = try bench {
            var count = 0
            for sample in samples {
                let id = try CommitIdentity.parseIdentity(sample)
                count &+= id.name.utf8.count
            }
            total = count
        }
        #expect(total > 0)
        print(String(format: "BENCH GitKit.CommitIdentity(10000): %.2f ms", ms))
    }

    @Test("Commit.init extractCoAuthors on 10,000 commits")
    func commitInit() throws {
        let now = Date(timeIntervalSince1970: 1_700_000_000)
        let author = CommitIdentity(name: "Dev", email: "dev@example.com", date: now)
        let body = (0..<8).map { "Line \($0) explaining the motivation and context for this change." }.joined(separator: "\n")
        let shas = (0..<10_000).map { String(format: "%040x", $0 + 1) }

        var total = 0
        let ms = bench {
            var count = 0
            for sha in shas {
                let commit = Commit(
                    sha: sha,
                    shortSha: String(sha.prefix(7)),
                    summary: "feat(core): update component logic",
                    body: body,
                    author: author,
                    committer: author,
                    parentSHAs: ["0000000000000000000000000000000000000001"],
                    trailers: [],
                    tags: []
                )
                count &+= commit.body.utf8.count
            }
            total = count
        }
        #expect(total > 0)
        print(String(format: "BENCH GitKit.CommitInit(10000): %.2f ms", ms))
    }

    @Test("parseRawLogWithNumstat on 5,000-file changeset")
    func rawLogWithNumstat() throws {
        var output = ""
        output.reserveCapacity(5_000 * 160)
        for i in 0..<5_000 {
            if i % 10 == 0 {
                output += ":100644 100644 aaaaaaa bbbbbbb R095\0Sources/Old/File\(i).swift\0Sources/New/File\(i).swift\0"
            } else {
                output += ":100644 100644 aaaaaaa bbbbbbb M\0Sources/Module\(i % 50)/File\(i).swift\0"
            }
        }
        for i in 0..<5_000 {
            if i % 10 == 0 {
                output += "12\t4\t\0Sources/Old/File\(i).swift\0Sources/New/File\(i).swift\0"
            } else {
                output += "25\t10\tSources/Module\(i % 50)/File\(i).swift\0"
            }
        }

        var count = 0
        let ms = try bench {
            let changeset = try parseRawLogWithNumstat(output, "abc", "def")
            count = changeset.files.count
        }
        #expect(count == 5_000)
        print(String(format: "BENCH GitKit.parseRawLogWithNumstat(5000): %.2f ms", ms))
    }

    @Test("parseNumstatEntries on 5,000 files")
    func numstatParsing() {
        var text = ""
        text.reserveCapacity(5_000 * 64)
        for i in 0..<5_000 {
            if i % 20 == 0 {
                text += "14\t3\t\0Sources/Old/File\(i).swift\0Sources/New/File\(i).swift\0"
            } else {
                text += "\(i % 200)\t\(i % 50)\tSources/Module\(i % 40)/File\(i).swift\0"
            }
        }
        let data = Data(text.utf8)

        var count = 0
        let ms = bench {
            let entries = parseNumstatEntries(data)
            count = entries.count
        }
        #expect(count == 5_000)
        print(String(format: "BENCH GitKit.parseNumstatEntries(5000): %.2f ms", ms))
    }

    @Test("DiffSelection equality with 5,000-line diffHunks")
    func diffSelectionEquality() {
        var lines: [DiffLine] = [
            DiffLine(text: "@@ -1,2500 +1,2500 @@", type: .hunk, originalLineNumber: 0, oldLineNumber: nil, newLineNumber: nil),
        ]
        for i in 1...5_000 {
            lines.append(DiffLine(
                text: "+let value\(i) = computeResult(\(i))",
                type: .add,
                originalLineNumber: i,
                oldLineNumber: nil,
                newLineNumber: i
            ))
        }
        let hunkA = DiffHunk(
            header: DiffHunkHeader(oldStartLine: 1, oldLineCount: 2500, newStartLine: 1, newLineCount: 2500),
            lines: lines,
            unifiedDiffStart: 0,
            unifiedDiffEnd: lines.count - 1,
            expansionType: .none
        )
        let linesB = lines.map {
            DiffLine(
                text: String($0.text),
                type: $0.type,
                originalLineNumber: $0.originalLineNumber,
                oldLineNumber: $0.oldLineNumber,
                newLineNumber: $0.newLineNumber,
                noTrailingNewLine: $0.noTrailingNewLine
            )
        }
        let hunkB = DiffHunk(
            header: DiffHunkHeader(oldStartLine: 1, oldLineCount: 2500, newStartLine: 1, newLineCount: 2500),
            lines: linesB,
            unifiedDiffStart: 0,
            unifiedDiffEnd: linesB.count - 1,
            expansionType: .none
        )
        let selectable = Set(1...5_000)
        let a = DiffSelection.selecting(Set(1...2_500), of: selectable, in: [hunkA])
        let b = DiffSelection.selecting(Set(1...2_500), of: selectable, in: [hunkB])

        var equalCount = 0
        let ms = bench {
            var matches = 0
            for _ in 0..<100 {
                if a == b {
                    matches += 1
                }
            }
            equalCount = matches
        }
        #expect(equalCount == 100)
        print(String(format: "BENCH GitKit.DiffSelectionEquals(100x5000lines): %.2f ms", ms))
    }

    @Test("diffHunkForIndex on 1,000 hunks (10,000 lookups)")
    func diffHunkLookup() {
        var hunks: [DiffHunk] = []
        hunks.reserveCapacity(1_000)
        var cursor = 0
        for i in 0..<1_000 {
            let line = DiffLine(text: "@@ -\(i * 10 + 1),5 +\(i * 10 + 1),5 @@", type: .hunk, originalLineNumber: cursor, oldLineNumber: nil, newLineNumber: nil)
            hunks.append(DiffHunk(
                header: DiffHunkHeader(oldStartLine: i * 10 + 1, oldLineCount: 5, newStartLine: i * 10 + 1, newLineCount: 5),
                lines: [line],
                unifiedDiffStart: cursor,
                unifiedDiffEnd: cursor + 9,
                expansionType: .both
            ))
            cursor += 10
        }

        var hits = 0
        let ms = bench {
            var count = 0
            for i in 0..<10_000 {
                if diffHunkForIndex(hunks, (i * 7) % cursor) != nil {
                    count += 1
                }
            }
            hits = count
        }
        #expect(hits == 10_000)
        print(String(format: "BENCH GitKit.diffHunkForIndex(10000x1000hunks): %.2f ms", ms))
    }

    @Test("git() invocation & getRemotes & getWorkingDirectoryLineCounts on temp repo")
    func gitSubprocessHotPaths() async throws {
        try await withIsolatedGitConfig { _ in
            let repo = try setupEmptyRepository()
            // Add 4 remotes and 1 file committed + 300 untracked files + 100 modified files.
            for r in 0..<4 {
                _ = try await git(["remote", "add", "remote\(r)", "https://example.com/org/repo\(r).git"], repo.path, "setup")
            }
            var trackedFiles: [WorkingDirectoryFileChange] = []
            for i in 0..<100 {
                let rel = "tracked-\(i).txt"
                let full = POSIXPath.join(repo.path, rel)
                try Data("line1\nline2\nline3\n".utf8).write(to: URL(exactFilePath: full))
                trackedFiles.append(WorkingDirectoryFileChange(path: rel, status: .modified(), selection: .fromInitialSelection(.all)))
            }
            _ = try await git(["add", "."], repo.path, "setup")
            _ = try await git(["commit", "-m", "initial"], repo.path, "setup")
            for i in 0..<100 {
                let rel = "tracked-\(i).txt"
                let full = POSIXPath.join(repo.path, rel)
                try Data("line1\nchanged-\(i)\nline3\nline4\n".utf8).write(to: URL(exactFilePath: full))
            }
            var untrackedFiles: [WorkingDirectoryFileChange] = []
            for i in 0..<300 {
                let rel = "untracked-\(i).txt"
                let full = POSIXPath.join(repo.path, rel)
                try Data("hello \(i)\nworld\n".utf8).write(to: URL(exactFilePath: full))
                untrackedFiles.append(WorkingDirectoryFileChange(path: rel, status: .untracked(), selection: .fromInitialSelection(.all)))
            }

            let remotesMs = try await benchAsync {
                let remotes = try await getRemotes(repo)
                #expect(remotes.count == 4)
            }
            print(String(format: "BENCH GitKit.getRemotes(4remotes): %.2f ms", remotesMs))

            let allFiles = trackedFiles + untrackedFiles
            let lineCountsMs = try await benchAsync {
                let counts = try await getWorkingDirectoryLineCounts(repo, allFiles, against: "HEAD")
                #expect(counts.count == 400)
            }
            print(String(format: "BENCH GitKit.getWorkingDirectoryLineCounts(100tracked+300untracked): %.2f ms", lineCountsMs))

            let isTextConvMs = await benchAsync {
                for i in 0..<10 {
                    _ = await isTextConverted(repo, "tracked-\(i).txt")
                }
            }
            print(String(format: "BENCH GitKit.isTextConverted(10files): %.2f ms", isTextConvMs))

            let gitCallMs = try await benchAsync(runs: 3) {
                for _ in 0..<20 {
                    _ = try await git(["rev-parse", "--git-dir"], repo.path, "bench")
                }
            }
            print(String(format: "BENCH GitKit.gitRevParse(20calls): %.2f ms", gitCallMs))
        }
    }
}
