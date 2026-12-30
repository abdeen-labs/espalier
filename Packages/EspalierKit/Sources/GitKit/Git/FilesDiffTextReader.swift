import Foundation

/// Reads the output of `git diff --patch-with-raw` as it arrives, leaving out
/// the diffs too large to describe a change with, so output of any size takes
/// little memory.
///
/// A file whose diff is over `maxFileSize` or has a line over `maxLineSize`
/// keeps git's headers (its name, and whether it's new, deleted, or renamed)
/// and has `leftOutNote` in place of its hunks. So does every file after the
/// text reaches `maxSize`. The list of changed files `--raw` puts first is
/// kept whole.
struct FilesDiffTextReader {
    static let leftOutNote = "[This file's diff is too large and is left out]\n"

    private static let patchPrefix = Data("diff --git ".utf8)
    private static let oldFilePrefix = Data("--- ".utf8)
    private static let hunkPrefix = Data("@@ ".utf8)
    private static let newline = UInt8(ascii: "\n")

    let maxFileSize: Int
    let maxLineSize: Int
    let maxSize: Int

    private(set) var text = Data()

    /// The line being read. In hunks, and while the rest of a file is left
    /// out, only its start is kept.
    private var line = Data()
    /// Where the current file's diff starts in `text`; nil before the first.
    private var patchStart: Int?
    /// Where its content starts, after git's headers.
    private var contentStart: Int?
    private var isInHunk = false
    private var isLeftOut = false

    init(maxFileSize: Int, maxLineSize: Int, maxSize: Int) {
        self.maxFileSize = maxFileSize
        self.maxLineSize = maxLineSize
        self.maxSize = maxSize
    }

    /// Reads the next of the output, split anywhere.
    mutating func read(_ chunk: Data) {
        var rest = chunk[...]
        while !rest.isEmpty {
            let end = rest.firstIndex(of: Self.newline)
            add(rest[..<(end ?? rest.endIndex)])
            guard let end else {
                return
            }
            finishLine(terminator: Data([Self.newline]))
            rest = rest[(end + 1)...]
        }
    }

    /// Reads a last line without a line break, once the output has ended.
    mutating func finish() {
        if !line.isEmpty {
            finishLine(terminator: Data())
        }
    }

    private mutating func add(_ bytes: Data) {
        guard isInHunk || isLeftOut else {
            line += bytes
            return
        }
        let limit = max(maxLineSize, Self.patchPrefix.count)
        line += bytes.prefix(limit + 1 - line.count)
        if line.count > limit, !isLeftOut {
            leaveOut()
        }
    }

    private mutating func finishLine(terminator: Data) {
        defer { line.removeAll(keepingCapacity: true) }

        // A hunk's lines start with a space, `+`, `-`, or `\`.
        if line.starts(with: Self.patchPrefix) {
            patchStart = text.count
            contentStart = nil
            isInHunk = false
            isLeftOut = false
        } else if isLeftOut {
            return
        } else if patchStart != nil, !isInHunk {
            isInHunk = line.starts(with: Self.hunkPrefix)
            if contentStart == nil, isInHunk || line.starts(with: Self.oldFilePrefix) {
                contentStart = text.count
            }
        }

        text += line
        text += terminator
        if let patchStart, text.count - patchStart > maxFileSize || text.count > maxSize {
            leaveOut()
        }
    }

    /// Replaces the current file's content with the note. A file with only
    /// headers, such as a binary one, stays as it is.
    private mutating func leaveOut() {
        guard let contentStart else {
            return
        }
        text.removeSubrange(contentStart...)
        text += Data(Self.leftOutNote.utf8)
        isLeftOut = true
    }
}
