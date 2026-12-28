// A text diff as rows: hunk headers, lines, and notes, with how tall each
// is. Worked out off the main actor, as a file can have thousands.

import CoreGraphics
import EspalierLink
import Foundation

nonisolated enum DiffRow: Sendable, Equatable {
    /// The diff has invisible characters that change how its text reads.
    case hiddenCharacters
    /// A hunk's header.
    case hunk(Int)
    case line(hunk: Int, line: Int)
    /// The file ends in the line above without a newline.
    case noNewline(LinkLine.Kind)
    /// Lines past the most the Mac sends.
    case omitted(Int)
}

/// The rows of a file's text diff, laid out for a width and font.
nonisolated struct DiffRows: Sendable {
    let content: TextDiffContent
    let metrics: CodeMetrics
    let rows: [DiffRow]
    /// Where each row starts, and at the end, where the last one ends.
    let tops: [CGFloat]
    /// The wrapped parts of the rows that have more than one.
    private let wrapped: [Int: [Range<Int>]]

    var height: CGFloat { tops.last ?? 0 }

    init(_ content: TextDiffContent, _ metrics: CodeMetrics) {
        self.content = content
        self.metrics = metrics
        var rows: [DiffRow] = []
        var tops: [CGFloat] = [0]
        var wrapped: [Int: [Range<Int>]] = [:]
        var top: CGFloat = 0
        func add(_ row: DiffRow, _ height: CGFloat) {
            rows.append(row)
            top += height
            tops.append(top)
        }
        if content.hasHiddenBidiCharacters {
            add(.hiddenCharacters, metrics.lineHeight * 2 + 16)
        }
        for (hunkIndex, hunk) in content.hunks.enumerated() {
            add(.hunk(hunkIndex), metrics.lineHeight + 8)
            for (lineIndex, line) in hunk.lines.enumerated() {
                let fragments = LineWrap.fragments(DisplayLine(line.text), metrics)
                if fragments.count > 1 {
                    wrapped[rows.count] = fragments
                }
                add(.line(hunk: hunkIndex, line: lineIndex), metrics.lineHeight * CGFloat(fragments.count))
                if line.hasNoTrailingNewline {
                    add(.noNewline(line.kind), metrics.lineHeight)
                }
            }
        }
        if content.omittedLineCount > 0 {
            add(.omitted(content.omittedLineCount), metrics.lineHeight * 2)
        }
        self.rows = rows
        self.tops = tops
        self.wrapped = wrapped
    }

    @concurrent
    static func make(_ content: TextDiffContent, _ metrics: CodeMetrics) async -> DiffRows {
        DiffRows(content, metrics)
    }

    func line(_ row: Int) -> LinkLine? {
        guard rows.indices.contains(row), case .line(let hunk, let line) = rows[row] else {
            return nil
        }
        return content.hunks[hunk].lines[line]
    }

    /// The parts of a line's row, `display` being its line.
    func fragments(_ row: Int, _ display: DisplayLine) -> [Range<Int>] {
        wrapped[row] ?? [0..<display.utf16Count]
    }

    /// The row at a height, the nearest when it's past an end; nil without
    /// rows.
    func row(at y: CGFloat) -> Int? {
        guard !rows.isEmpty else {
            return nil
        }
        var low = 0
        var high = rows.count - 1
        while low < high {
            let middle = (low + high + 1) / 2
            if tops[middle] <= y {
                low = middle
            } else {
                high = middle - 1
            }
        }
        return low
    }

    /// The nearest row with a line of code to `row`, itself first.
    func lineRow(near row: Int) -> Int? {
        for distance in 0..<max(rows.count, 1) {
            for candidate in [row + distance, row - distance] where line(candidate) != nil {
                return candidate
            }
        }
        return nil
    }

    /// The row of a line by its number in the new file (the old one, for a
    /// deleted line), or the first line past it: where reading goes on in a
    /// newer version.
    func row(ofNumber number: Int, isOld: Bool) -> Int? {
        rows.indices.first { row in
            guard let line = line(row), let own = isOld ? line.oldNumber : line.newNumber else {
                return false
            }
            return own >= number
        }
    }

    /// The code from one place to another, as the Mac has it: whole lines
    /// joined by newlines, their tabs intact.
    func text(from start: (row: Int, offset: Int), to end: (row: Int, offset: Int)) -> String {
        guard start.row <= end.row else {
            return ""
        }
        var lines: [String] = []
        for row in start.row...end.row {
            guard let line = line(row) else {
                continue
            }
            let display = DisplayLine(line.text)
            let length = line.text.utf16.count
            let from = row == start.row ? min(display.sourceOffset(start.offset), length) : 0
            let to = row == end.row ? min(display.sourceOffset(end.offset), length) : length
            let text = line.text as NSString
            lines.append(from < to ? text.substring(with: NSRange(location: from, length: to - from)) : "")
        }
        return lines.joined(separator: "\n")
    }
}
