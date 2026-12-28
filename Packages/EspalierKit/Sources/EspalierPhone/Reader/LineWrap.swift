// Where a line wraps. The rest of a wrapped line hangs two columns in from
// where its code starts. Plain lines are counted in columns, since the code
// font is monospaced; Core Text measures the others.

import CoreText
import EspalierPhoneDesign
import Foundation

/// The code font at a size, and the space there is for it.
nonisolated struct CodeMetrics: Sendable, Hashable {
    let fontSize: CGFloat
    /// The width code has to wrap in.
    let width: CGFloat

    /// A column's width: every character of Maple Mono is 0.6 of its size.
    var column: CGFloat { fontSize * 0.6 }
    var lineHeight: CGFloat { (fontSize * 1.59).rounded() }

    /// How many columns fit.
    var columns: Int { max(8, Int((width + 0.01) / column)) }

    var font: CTFont { PhoneFonts.code(size: fontSize) }

    /// The columns the rest of a wrapped line hangs in by: a line that's
    /// deep in still gets half of the width.
    func hang(_ line: DisplayLine) -> Int {
        min(line.indent + 2, columns / 2)
    }
}

nonisolated enum LineWrap {
    /// The parts of `line`, in UTF-16 offsets, each on a line of its own.
    /// There's always one, and together they're the whole line.
    static func fragments(_ line: DisplayLine, _ metrics: CodeMetrics) -> [Range<Int>] {
        if line.isPlain {
            return line.utf16Count <= metrics.columns ? [0..<line.utf16Count] : plain(Array(line.text.utf8), metrics.columns, hang: metrics.hang(line))
        }
        return measured(line, metrics)
    }

    private static func plain(_ text: [UInt8], _ columns: Int, hang: Int) -> [Range<Int>] {
        var fragments: [Range<Int>] = []
        var start = 0
        var room = columns
        while text.count - start > room {
            let limit = start + room
            let end = breakPoint(text, start, limit)
            fragments.append(start..<end)
            start = end
            room = columns - hang
        }
        fragments.append(start..<text.count)
        return fragments
    }

    /// Where the line from `start` breaks, at `limit` at the latest: after a
    /// space, else after punctuation, else anywhere, as long as that leaves
    /// a third of the line or more.
    private static func breakPoint(_ text: [UInt8], _ start: Int, _ limit: Int) -> Int {
        // Space may hang past the end.
        var limit = limit
        if text[limit] == 0x20 {
            while limit < text.count, text[limit] == 0x20 {
                limit += 1
            }
            return limit
        }
        let earliest = start + max(1, (limit - start) / 3)
        // A run of space that starts the line doesn't break from its code.
        let code = text[start...].firstIndex { $0 != 0x20 } ?? limit
        if let space = stride(from: limit, to: max(earliest, code), by: -1).first(where: { text[$0 - 1] == 0x20 }) {
            return space
        }
        let punctuation = Set("()[]{},;:.=/&|+-<>_".utf8)
        return stride(from: limit, to: max(earliest, code), by: -1).first { punctuation.contains(text[$0 - 1]) } ?? limit
    }

    private static func measured(_ line: DisplayLine, _ metrics: CodeMetrics) -> [Range<Int>] {
        let string = NSAttributedString(string: line.text, attributes: [NSAttributedString.Key(kCTFontAttributeName as String): metrics.font])
        let typesetter = CTTypesetterCreateWithAttributedString(string)
        let hang = Double(metrics.hang(line)) * metrics.column
        var fragments: [Range<Int>] = []
        var start = 0
        while start < string.length {
            let width = fragments.isEmpty ? metrics.width : metrics.width - hang
            var length = CTTypesetterSuggestLineBreak(typesetter, start, width)
            if length <= 0 {
                length = CTTypesetterSuggestClusterBreak(typesetter, start, width)
            }
            // A character wider than the line takes one to itself.
            if length <= 0 {
                length = (line.text as NSString).rangeOfComposedCharacterSequence(at: start).length
            }
            fragments.append(start..<min(start + length, string.length))
            start += length
        }
        return fragments.isEmpty ? [0..<0] : fragments
    }
}
