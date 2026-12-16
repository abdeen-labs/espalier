// Opt-in release-mode benchmarks for EspalierCore hot paths.
//
// Run with:
//     ESPALIER_PERF=1 swift test -c release --filter CorePerformanceTests

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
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

@Suite("EspalierCore performance benchmarks", .serialized, .enabled(if: isEnabled), .offline) @MainActor
struct CorePerformanceTests {
    @Test("updateChangedFiles on 10,000 changed files")
    func changesReconciler() {
        let files = (0..<10_000).map { i in
            WorkingDirectoryFileChange(
                path: "Sources/Module\(99 - (i % 100))/SubDir\(i % 17)/File_\(i).swift",
                status: i % 3 == 0 ? .new() : .modified(),
                selection: .fromInitialSelection(.all)
            )
        }
        let workingDir = WorkingDirectoryStatus.fromFiles(files)
        let status = StatusResult(
            currentBranch: "main",
            currentUpstreamBranch: nil,
            currentTip: "0000000000000000000000000000000000000001",
            branchAheadBehind: nil,
            exists: true,
            mergeHeadFound: false,
            squashMsgFound: false,
            rebaseInternalState: nil,
            isCherryPickingHeadFound: false,
            workingDirectory: workingDir,
            doConflictedFilesExist: false
        )
        let selection: ChangesSelection = .workingDirectory(fileIDs: [files[5_000].id])

        var resultCount = 0
        let ms = bench {
            let result = updateChangedFiles(
                workingDirectory: workingDir,
                selection: selection,
                status: status,
                clearPartialState: false
            )
            resultCount = result.workingDirectory.files.count
        }
        #expect(resultCount == 10_000)
        print(String(format: "BENCH EspalierCore.updateChangedFiles(10000): %.2f ms", ms))
    }

    @Test("RepositoryRefresher .full refresh on repo with 100 branches, 100 tags, 3 remotes")
    func fullRefresh() async throws {
        try await withIsolatedGitConfig { _ in
            let repo = try setupEmptyRepository()
            for r in 0..<3 {
                _ = try await git(["remote", "add", "remote\(r)", "https://example.com/org/repo\(r).git"], repo.path, "setup")
            }
            let filePath = POSIXPath.join(repo.path, "README.md")
            try Data("hello\n".utf8).write(to: URL(exactFilePath: filePath))
            _ = try await git(["add", "README.md"], repo.path, "setup")
            _ = try await git(["commit", "-m", "initial"], repo.path, "setup")
            let head = JSCompat.trim(try await git(["rev-parse", "HEAD"], repo.path, "setup").stdout)

            var refCommands = ""
            for i in 0..<100 {
                refCommands += "create refs/heads/branch-\(i) \(head)\n"
                refCommands += "create refs/tags/v1.0.\(i) \(head)\n"
            }
            let updated = try await Dugite.exec(["update-ref", "--stdin"], repo.path, options: Dugite.ExecutionOptions(stdin: Data(refCommands.utf8)))
            #expect(updated.exitCode == 0)

            let harness = try AppHarness()
            let app = await harness.loadedApp()
            let model = try await harness.addAndSelect(repo, to: app)

            let ms = await benchAsync {
                await model.refresh(.full, reason: .user)
                await model.idle()
            }
            #expect(model.gitState.branches.all.count >= 101)
            #expect((model.gitState.tags ?? [:]).count == 100)
            print(String(format: "BENCH EspalierCore.fullRefresh(100br+100tags+3rem): %.2f ms", ms))
            await app.idle()
        }
    }
}
