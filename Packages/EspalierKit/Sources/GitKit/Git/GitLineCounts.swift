// The lines each changed file adds and removes, which Changes shows on its
// rows ("+10 −2").
//
// Read-only: git runs with `--no-optional-locks`, so it never refreshes the
// index behind an operation's back, and untracked files are read, never
// opened for writing.

import Darwin
import EspalierSupport
import Foundation

/// The most bytes an untracked file may have for its lines to be counted:
/// `MaxReasonableDiffSize`, past which its diff is too large to show anyway.
public let untrackedLineCountSizeLimit = MaxReasonableDiffSize

/// How many leading bytes decide that a file is binary: git's
/// `buffer_is_binary` looks for a NUL in the first 8,000.
let binaryDetectionLength = 8_000

/// Each changed file's lines added and removed against `commitish`, its
/// staged and unstaged changes together, by the file's ID.
///
/// - Tracked files: `git diff --numstat` of the working tree against
///   `commitish` (the empty tree when HEAD is unborn), without rename
///   detection, so every path counts on its own. A rename the status found
///   counts as git's rename of the old path to the new one (`-M`, only
///   among the renames), so a file moved without changes adds and removes
///   nothing; when git doesn't pair them (the content changed too much),
///   the new path's lines count as added and the old path's as removed.
/// - Untracked files: their lines, counted as `git diff --no-index`
///   would (a last line without a newline counts; a symbolic link is one
///   line), up to `untrackedLineCountSizeLimit` bytes.
///
/// Binary files, submodules, conflicted files, untracked files past the
/// size limit, and anything that isn't a regular file or a symbolic link
/// have no entry, nor do files git reports no change for.
///
/// - Parameter commitish: The commit to count against, HEAD's as the status
///   saw it; nil when HEAD is unborn.
public func getWorkingDirectoryLineCounts(
    _ repository: Repository,
    _ files: [WorkingDirectoryFileChange],
    against commitish: String?
) async throws -> [ExactString: FileLineCount] {
    var tracked: [WorkingDirectoryFileChange] = []
    var untracked: [WorkingDirectoryFileChange] = []
    for file in files where file.status.submoduleStatus == nil {
        switch file.status {
        case .conflicted:
            continue
        case .untracked:
            untracked.append(file)
        default:
            tracked.append(file)
        }
    }

    var counts: [ExactString: FileLineCount] = [:]
    if !tracked.isEmpty {
        let base: String
        if let commitish {
            base = commitish
        } else {
            base = try await getNullTreeSHA(repository)
        }
        try Task.checkCancellation()

        var paths: [String] = []
        var renames: [WorkingDirectoryFileChange] = []
        for file in tracked {
            paths.append(file.path)
            if case .renamed(let oldPath, _, _) = file.status {
                paths.append(oldPath)
                renames.append(file)
            }
        }
        // When many files are tracked, passing all paths as CLI pathspecs makes
        // git compile/match O(files * pathspecs) and risks hitting ARG_MAX.
        // Without pathspecs, git diff already returns only changed tracked files
        // and we look up only the requested `tracked` paths in `byPath`.
        let scopedPaths: [String]? = paths.count <= 64 ? paths : nil

        let noRenameEntries: [NumstatEntry]
        let renameEntries: [NumstatEntry]
        if !renames.isEmpty {
            let renamePaths: [String]? = renames.count <= 32
                ? renames.flatMap { [$0.status.oldPath ?? $0.path, $0.path] }
                : nil
            async let baseRun = diffNumstat(repository, base, paths: scopedPaths, detectsRenames: false)
            async let renameRun = diffNumstat(repository, base, paths: renamePaths, detectsRenames: true)
            (noRenameEntries, renameEntries) = try await (baseRun, renameRun)
        } else {
            noRenameEntries = try await diffNumstat(repository, base, paths: scopedPaths, detectsRenames: false)
            renameEntries = []
        }

        let byPath = numstatByPath(noRenameEntries)

        // The renames as git pairs them, by their new path.
        var pairs: [ExactString: NumstatEntry] = [:]
        if !renameEntries.isEmpty {
            pairs.reserveCapacity(renameEntries.count)
            for entry in renameEntries where entry.oldPath != nil {
                pairs[ExactString(entry.path)] = entry
            }
        }

        counts.reserveCapacity(tracked.count + untracked.count)
        for file in tracked {
            let count: FileLineCount?
            if case .renamed(let oldPath, _, _) = file.status {
                if let pair = pairs[ExactString(file.path)], let pairedPath = pair.oldPath,
                   ExactString(pairedPath) == ExactString(oldPath) {
                    count = pair.lineCount
                } else {
                    count = combined(byPath[ExactString(file.path)], byPath[ExactString(oldPath)])
                }
            } else {
                count = byPath[ExactString(file.path)]?.lineCount
            }
            if let count {
                counts[ExactString(file.id)] = count
            }
        }
    }

    if !untracked.isEmpty {
        var readBuffer = [UInt8](repeating: 0, count: 64 * 1024)
        for file in untracked {
            try Task.checkCancellation()
            if let count = countUntrackedLines(POSIXPath.join(repository.path, file.path), buffer: &readBuffer) {
                counts[ExactString(file.id)] = count
            }
        }
    }
    return counts
}

/// One entry of `git diff --numstat -z`: nil counts for a binary file
/// (`-`), and the old path of a rename or copy.
struct NumstatEntry: Equatable, Sendable {
    var added: Int?
    var deleted: Int?
    var path: String
    var oldPath: String?

    /// The counts, or nil for a binary file.
    var lineCount: FileLineCount? {
        guard let added, let deleted else {
            return nil
        }
        return FileLineCount(added: added, deleted: deleted)
    }
}

/// Runs `git diff --numstat -z` of the working tree against `base` for
/// `paths` (as literal pathspecs, or all changed tracked files when nil),
/// with or without rename detection.
private func diffNumstat(_ repository: Repository, _ base: String, paths: [String]?, detectsRenames: Bool) async throws -> [NumstatEntry] {
    var args = [
        "--no-optional-locks",
        "diff",
        "--numstat",
        "-z",
        "--no-ext-diff",
        "--ignore-submodules=all",
        detectsRenames ? "-M" : "--no-renames",
        base,
    ]
    if let paths {
        args.append("--")
        args.append(contentsOf: literalPathspecs(paths))
    }
    let result = try await git(args, repository.path, "getWorkingDirectoryLineCounts")
    return parseNumstatEntries(result.stdoutData)
}

/// The entries of `git diff --numstat -z` output: `<added>\t<deleted>\t
/// <path>\0`, or for a rename or copy `<added>\t<deleted>\t\0<old path>\0
/// <new path>\0`; `-` counts for a binary file. A field that isn't an entry
/// is skipped.
func parseNumstatEntries(_ output: Data) -> [NumstatEntry] {
    let tab = UInt8(ascii: "\t")
    return output.withUnsafeBytes { rawBuffer -> [NumstatEntry] in
        guard let base = rawBuffer.bindMemory(to: UInt8.self).baseAddress else {
            return []
        }
        let total = rawBuffer.count
        guard total > 0 else {
            return []
        }

        // Collect NUL-separated byte ranges directly without allocating a `Data` per field.
        var fieldStarts: [Int] = []
        var fieldEnds: [Int] = []
        let est = max(total / 40, 8)
        fieldStarts.reserveCapacity(est)
        fieldEnds.reserveCapacity(est)

        var pos = 0
        while pos <= total {
            let remaining = total - pos
            if remaining > 0, let found = memchr(base + pos, 0, remaining) {
                let end = base.distance(to: UnsafePointer(found.assumingMemoryBound(to: UInt8.self)))
                fieldStarts.append(pos)
                fieldEnds.append(end)
                pos = end + 1
            } else {
                fieldStarts.append(pos)
                fieldEnds.append(total)
                break
            }
        }

        @inline(__always)
        func parseCount(_ start: Int, _ end: Int) -> Int? {
            guard start < end else { return nil }
            var value = 0
            var idx = start
            while idx < end {
                let b = base[idx]
                guard b >= UInt8(ascii: "0"), b <= UInt8(ascii: "9") else {
                    return nil
                }
                let (mul, o1) = value.multipliedReportingOverflow(by: 10)
                let (add, o2) = mul.addingReportingOverflow(Int(b - UInt8(ascii: "0")))
                if o1 || o2 { return nil }
                value = add
                idx += 1
            }
            return value
        }

        @inline(__always)
        func decode(_ start: Int, _ end: Int) -> String {
            guard start < end else { return "" }
            return String(decoding: UnsafeBufferPointer(start: base + start, count: end - start), as: UTF8.self)
        }

        var entries: [NumstatEntry] = []
        entries.reserveCapacity(fieldStarts.count)
        let fieldCount = fieldStarts.count
        var i = 0
        while i < fieldCount {
            let start = fieldStarts[i]
            let end = fieldEnds[i]
            i += 1
            let len = end - start
            guard len > 0,
                  let tab1Ptr = memchr(base + start, Int32(tab), len)
            else {
                continue
            }
            let tab1 = base.distance(to: UnsafePointer(tab1Ptr.assumingMemoryBound(to: UInt8.self)))
            let afterTab1 = tab1 + 1
            guard afterTab1 <= end,
                  let tab2Ptr = memchr(base + afterTab1, Int32(tab), end - afterTab1)
            else {
                continue
            }
            let tab2 = base.distance(to: UnsafePointer(tab2Ptr.assumingMemoryBound(to: UInt8.self)))
            let pathStart = tab2 + 1

            var added = parseCount(start, tab1)
            var deleted = parseCount(afterTab1, tab2)
            let path: String
            var oldPath: String?
            if pathStart == end {
                guard i + 1 < fieldCount else {
                    break
                }
                oldPath = decode(fieldStarts[i], fieldEnds[i])
                path = decode(fieldStarts[i + 1], fieldEnds[i + 1])
                i += 2
            } else {
                path = decode(pathStart, end)
            }
            if added == nil || deleted == nil {
                added = nil
                deleted = nil
            }
            entries.append(NumstatEntry(added: added, deleted: deleted, path: path, oldPath: oldPath))
        }
        return entries
    }
}

/// The entries by path, a path listed twice (a file turned into a
/// symbolic link, which git may report as a deletion and an addition)
/// counting both.
private func numstatByPath(_ entries: [NumstatEntry]) -> [ExactString: NumstatEntry] {
    var byPath: [ExactString: NumstatEntry] = [:]
    for entry in entries {
        let key = ExactString(entry.path)
        guard let existing = byPath[key] else {
            byPath[key] = entry
            continue
        }
        var merged = existing
        if let count = combined(existing, entry) {
            merged.added = count.added
            merged.deleted = count.deleted
        } else {
            merged.added = nil
            merged.deleted = nil
        }
        byPath[key] = merged
    }
    return byPath
}

/// Two entries' counts together: nil when either is binary or neither
/// exists.
private func combined(_ first: NumstatEntry?, _ second: NumstatEntry?) -> FileLineCount? {
    guard first != nil || second != nil else {
        return nil
    }
    var added = 0
    var deleted = 0
    for entry in [first, second].compactMap({ $0 }) {
        guard let count = entry.lineCount, let entryAdded = count.added, let entryDeleted = count.deleted else {
            return nil
        }
        added += entryAdded
        deleted += entryDeleted
    }
    return FileLineCount(added: added, deleted: deleted)
}

/// An untracked file's lines, all added, as `git diff --no-index` counts
/// them: the newlines, plus a last line without one. A symbolic link is one
/// line (its target). Nil for a binary file (a NUL in its first 8,000
/// bytes), a file over `limit` bytes, one that can't be read, and anything
/// that isn't a regular file or a symbolic link (a nested repository's
/// folder, a FIFO, which is never opened).
func countUntrackedLines(_ path: String, limit: Int = untrackedLineCountSizeLimit) -> FileLineCount? {
    var buffer = [UInt8](repeating: 0, count: 64 * 1024)
    return countUntrackedLines(path, limit: limit, buffer: &buffer)
}

func countUntrackedLines(_ path: String, limit: Int = untrackedLineCountSizeLimit, buffer: inout [UInt8]) -> FileLineCount? {
    var info = stat()
    guard lstat(path, &info) == 0 else {
        return nil
    }
    switch info.st_mode & S_IFMT {
    case S_IFLNK:
        return FileLineCount(added: 1, deleted: 0)
    case S_IFREG:
        break
    default:
        return nil
    }
    guard info.st_size <= off_t(limit) else {
        return nil
    }

    // No following a link put in its place since, and no waiting on a FIFO.
    let descriptor = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
    guard descriptor >= 0 else {
        return nil
    }
    defer { close(descriptor) }
    guard fstat(descriptor, &info) == 0, (info.st_mode & S_IFMT) == S_IFREG, info.st_size <= off_t(limit) else {
        return nil
    }
    if info.st_size == 0 {
        return FileLineCount(added: 0, deleted: 0)
    }

    var newlines = 0
    var total = 0
    var lastByte: UInt8?
    let readCap = min(buffer.count, max(Int(info.st_size) + 1, 4096))
    while true {
        let bytesRead = buffer.withUnsafeMutableBytes { Darwin.read(descriptor, $0.baseAddress, readCap) }
        if bytesRead < 0 {
            if errno == EINTR {
                continue
            }
            return nil
        }
        if bytesRead == 0 {
            break
        }
        let isBinary = buffer.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress else { return false }
            if total < binaryDetectionLength {
                let checkLen = min(bytesRead, binaryDetectionLength - total)
                if memchr(base, 0, checkLen) != nil {
                    return true
                }
            }
            var offset = 0
            while offset < bytesRead, let nl = memchr(base + offset, Int32(UInt8(ascii: "\n")), bytesRead - offset) {
                newlines += 1
                offset = base.distance(to: UnsafeRawPointer(nl)) + 1
            }
            return false
        }
        if isBinary {
            return nil
        }
        total += bytesRead
        // The file grew past the limit while it was read.
        if total > limit {
            return nil
        }
        lastByte = buffer[bytesRead - 1]
    }
    let lines = newlines + (lastByte != nil && lastByte != UInt8(ascii: "\n") ? 1 : 0)
    return FileLineCount(added: lines, deleted: 0)
}
