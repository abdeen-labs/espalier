// A file's code as one run of text, for selecting it: its lines as they're
// drawn, a newline between them. A place in it is a UTF-16 offset.

import EspalierLink
import Foundation

nonisolated struct DiffText: Sendable {
    let rows: DiffRows
    /// The rows with a line, in order.
    let lineRows: [Int]
    /// Where each of them starts.
    private let starts: [Int]
    let length: Int

    init(_ rows: DiffRows) {
        self.rows = rows
        var lineRows: [Int] = []
        var starts: [Int] = []
        var offset = 0
        for row in rows.rows.indices {
            if let line = rows.line(row) {
                lineRows.append(row)
                starts.append(offset)
                offset += DisplayLine(line.text).utf16Count + 1
            }
        }
        self.lineRows = lineRows
        self.starts = starts
        length = max(0, offset - 1)
    }

    /// The row an offset is in, and where in it.
    func place(_ offset: Int) -> (row: Int, offset: Int)? {
        guard !starts.isEmpty else {
            return nil
        }
        var low = 0
        var high = starts.count - 1
        while low < high {
            let middle = (low + high + 1) / 2
            if starts[middle] <= offset {
                low = middle
            } else {
                high = middle - 1
            }
        }
        return (lineRows[low], max(0, offset - starts[low]))
    }

    /// The offset of a place in a row with a line.
    func offset(row: Int, _ offset: Int) -> Int {
        guard let index = lineRows.firstIndex(where: { $0 >= row }) else {
            return length
        }
        return lineRows[index] == row ? starts[index] + offset : starts[index]
    }

    /// The text as it's drawn.
    func drawn(_ range: Range<Int>) -> String {
        guard let start = place(range.lowerBound), let end = place(range.upperBound) else {
            return ""
        }
        var parts: [String] = []
        for row in start.row...end.row {
            guard let line = rows.line(row) else {
                continue
            }
            let text = DisplayLine(line.text).text as NSString
            let from = row == start.row ? min(start.offset, text.length) : 0
            let to = row == end.row ? min(end.offset, text.length) : text.length
            parts.append(from < to ? text.substring(with: NSRange(location: from, length: to - from)) : "")
        }
        return parts.joined(separator: "\n")
    }

    /// The code there, as the Mac has it: what's copied.
    func source(_ range: Range<Int>) -> String {
        guard let start = place(range.lowerBound), let end = place(range.upperBound) else {
            return ""
        }
        return rows.text(from: start, to: end)
    }
}
