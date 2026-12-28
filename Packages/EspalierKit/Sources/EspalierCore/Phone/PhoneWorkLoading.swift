// Loads what the iPhone shows of a piece of work: All Work's files and
// commits for any worktree, whether or not its repository is the selected
// one. Git only reads here, and runs one process at a time.

import Darwin
import EspalierLink
import EspalierSupport
import Foundation
import GitKit

/// The worktree to load.
struct PhoneWorkRequest: Sendable {
    /// The worktree's folder.
    let path: String
    let record: RepositoryRecord
    /// The repository's remotes' names, when they're known.
    let remoteNames: [String]
}

/// A piece of work as it was on disk when it loaded.
struct LoadedWork: Sendable {
    /// A file, with what the iPhone shows of it.
    struct File: Sendable {
        let change: CommittedFileChange
        let summary: WorkFile
    }

    let repository: Repository
    /// What the work is compared with, by its full ref; nil without a base.
    let baseRef: String?
    let baseName: String?
    /// The commit the files are compared with: the merge base, or HEAD
    /// when only the uncommitted changes are listed (the empty tree, on a
    /// branch with no commit yet).
    let comparedWith: String
    let commits: [CommitSummary]
    let commitCount: Int
    let files: [File]
    let hasUncommittedChanges: Bool

    func file(_ id: FileID) -> File? {
        files.first { $0.summary.id == id }
    }
}

/// The most commits a detail has.
let phoneCommitLimit = 100

/// Loads the work in a worktree: everything since its base, as All Work
/// lists it, or the uncommitted changes when there are no commits since it,
/// or no base. Nil when the folder is gone or isn't a repository.
@concurrent
func loadWork(_ request: PhoneWorkRequest) async throws -> LoadedWork? {
    guard let paths = await resolveWatchedPaths(request.path) else {
        return nil
    }
    let repository = Repository(path: request.path, gitDir: paths.gitDirectory)
    guard let status = try await getStatus(repository) else {
        return nil
    }
    let changed = status.workingDirectory.files
    let untracked = changed.filter { $0.status.kind == .untracked }

    var base: AllWorkBase?
    var comparison: AllWorkComparison?
    if case .valid(let current) = tipFromStatus(status, remoteNames: request.remoteNames) {
        let branches = try await loadComparisonBranches(repository, record: request.record)
        base = allWorkBase(of: current, record: request.record, branches: branches)
        if let base {
            comparison = try await loadAllWork(AllWorkRequest(repository: repository, base: base, wantsFiles: false, untracked: []))?.comparison
        }
    }

    let comparedWith: String
    var commits: [CommitSummary] = []
    if let comparison, comparison.commitCount > 0 {
        comparedWith = comparison.mergeBase
        commits = try await loadCommits(repository, since: comparison.mergeBase)
    } else if let tip = status.currentTip, !tip.isEmpty {
        comparedWith = tip
    } else {
        comparedWith = try await getNullTreeSHA(repository)
    }

    let files = try await loadAllWorkFiles(repository, since: comparedWith, untracked: untracked)
    let untrackedCounts = try await getWorkingDirectoryLineCounts(repository, untracked, against: nil)
    var uncommitted: Set<ExactString> = []
    var conflicted: Set<ExactString> = []
    for file in changed {
        uncommitted.insert(ExactString(file.path))
        if let oldPath = file.status.oldPath {
            uncommitted.insert(ExactString(oldPath))
        }
        if file.status.kind == .conflicted {
            conflicted.insert(ExactString(file.path))
        }
    }

    return LoadedWork(
        repository: repository,
        baseRef: base?.ref,
        baseName: comparison == nil ? nil : base?.name,
        comparedWith: comparedWith,
        commits: commits,
        commitCount: comparison?.commitCount ?? 0,
        files: files.map { file in
            let change = file.change
            let count = file.lineCount ?? untrackedCounts[ExactString(change.id)]
            let path = ExactString(change.path)
            return LoadedWork.File(
                change: change,
                summary: WorkFile(
                    id: phoneFileID(change.path),
                    path: change.path,
                    oldPath: change.status.oldPath,
                    status: conflicted.contains(path) ? .conflicted : FileStatus(change.status.kind),
                    additions: count?.added,
                    deletions: count?.deleted,
                    contentID: file.contentID,
                    isUncommitted: uncommitted.contains(path) || change.status.oldPath.map { uncommitted.contains(ExactString($0)) } == true,
                    changedAt: modificationDate(POSIXPath.join(repository.path, change.path))
                )
            )
        },
        hasUncommittedChanges: !changed.isEmpty
    )
}

/// The commits since `mergeBase`, the newest first.
@concurrent
private func loadCommits(_ repository: Repository, since mergeBase: String) async throws -> [CommitSummary] {
    let range = revRange(mergeBase, "HEAD")
    let commits = try await getCommits(repository, range, limit: phoneCommitLimit)
    let local = Set(try await getCommits(repository, range, limit: phoneCommitLimit, additionalArgs: ["--not", "--remotes"]).map(\.sha))
    return commits.map { CommitSummary($0, isLocal: local.contains($0.sha)) }
}

/// A commit's files.
@concurrent
func loadCommitFiles(_ repository: Repository, _ sha: String) async throws -> [LoadedWork.File] {
    let changeset = try await getChangedFiles(repository, sha)
    return changeset.files.map { change in
        let count = changeset.lineCounts[change.id]
        return LoadedWork.File(
            change: change,
            summary: WorkFile(
                id: phoneFileID(change.path),
                path: change.path,
                oldPath: change.status.oldPath,
                status: FileStatus(change.status.kind),
                additions: count?.added,
                deletions: count?.deleted,
                // What a commit has never changes.
                contentID: sha
            )
        )
    }
}

extension CommitSummary {
    init(_ commit: Commit, isLocal: Bool) {
        self.init(
            sha: commit.sha,
            summary: commit.summary,
            body: JSCompat.trim(commit.body),
            authorName: commit.author.name,
            date: commit.author.date,
            isLocal: isLocal
        )
    }
}

extension FileStatus {
    init(_ kind: AppFileStatusKind) {
        self = switch kind {
        case .new, .untracked: .added
        case .modified: .modified
        case .deleted: .deleted
        case .copied: .copied
        case .renamed: .renamed
        case .conflicted: .conflicted
        }
    }
}

/// When the file at `path` was last written; nil when it isn't there.
private func modificationDate(_ path: String) -> Date? {
    var info = stat()
    guard lstat(path, &info) == 0 else {
        return nil
    }
    return Date(timeIntervalSince1970: TimeInterval(info.st_mtimespec.tv_sec) + TimeInterval(info.st_mtimespec.tv_nsec) / 1e9)
}
