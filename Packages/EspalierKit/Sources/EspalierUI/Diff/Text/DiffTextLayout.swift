// Monospace arithmetic for the diff's text. A line's display width is
// counted in columns: tabs advance to the next tab stop, East Asian wide
// characters count as 2, combining marks and other zero-width characters as
// 0, and everything else as 1. Wrapping breaks at exactly the columns that
// fit, and a wrapped line's continuation lines hang under its first
// character that isn't a space or tab, two columns further in (at most
// halfway across), so a row's height is 1 + ⌈(columns − columns per line) ÷
// (columns per line − indent)⌉ lines, computed for every row on a width
// change without measuring any text. Lines with tabs or wide characters
// that need wrapping are laid out scalar by scalar (a wide character that
// doesn't fit moves to the next line; a tab stops at the end of a line).
// Text that reads right to left (Arabic, Hebrew) counts its columns the
// same way, and is a run of its own on its visual line: the run takes the
// columns its characters count, and is laid out right to left in them
// (`BidiLevels`).
// Offsets are UTF-16 code units, as NSString's are.

import Foundation
import GitKit

/// Display columns of characters.
nonisolated enum DisplayColumns {
    /// The columns a scalar takes, other than a tab: 0, 1, or 2.
    static func width(of scalar: Unicode.Scalar) -> Int {
        let value = scalar.value
        if value < 0x7F {
            return value >= 0x20 ? 1 : 0
        }
        if value < 0xA0 {
            return 0
        }
        if value == 0x00AD {
            return 1
        }
        if isZeroWidth(scalar) {
            return 0
        }
        return isWide(value) ? 2 : 1
    }

    /// Whether a scalar takes no columns: combining and enclosing marks,
    /// format characters (zero-width joiners, bidirectional controls), and
    /// Hangul medial and final jamo.
    private static func isZeroWidth(_ scalar: Unicode.Scalar) -> Bool {
        let value = scalar.value
        if (0x1160...0x11FF).contains(value) || value == 0x200B {
            return true
        }
        switch scalar.properties.generalCategory {
        case .nonspacingMark, .enclosingMark, .format:
            return true
        default:
            return false
        }
    }

    /// Whether a code point is East Asian Wide or Fullwidth (the ranges
    /// terminals use), or an emoji shown as one.
    private static func isWide(_ value: UInt32) -> Bool {
        switch value {
        case 0x1100...0x115F, 0x231A...0x231B, 0x2329...0x232A, 0x23E9...0x23EC, 0x23F0, 0x23F3,
             0x25FD...0x25FE, 0x2614...0x2615, 0x2648...0x2653, 0x267F, 0x2693, 0x26A1, 0x26AA...0x26AB,
             0x26BD...0x26BE, 0x26C4...0x26C5, 0x26CE, 0x26D4, 0x26EA, 0x26F2...0x26F3, 0x26F5, 0x26FA,
             0x26FD, 0x2705, 0x270A...0x270B, 0x2728, 0x274C, 0x274E, 0x2753...0x2755, 0x2757,
             0x2795...0x2797, 0x27B0, 0x27BF, 0x2B1B...0x2B1C, 0x2B50, 0x2B55,
             0x2E80...0x303E, 0x3041...0x33FF, 0x3400...0x4DBF, 0x4E00...0x9FFF, 0xA000...0xA4CF,
             0xA960...0xA97F, 0xAC00...0xD7A3, 0xF900...0xFAFF, 0xFE10...0xFE19, 0xFE30...0xFE6F,
             0xFF00...0xFF60, 0xFFE0...0xFFE6,
             0x16FE0...0x16FE4, 0x17000...0x18CFF, 0x1B000...0x1B2FF,
             0x1F004, 0x1F0CF, 0x1F18E, 0x1F191...0x1F19A, 0x1F200...0x1F251,
             0x1F300...0x1F64F, 0x1F680...0x1F6FF, 0x1F7E0...0x1F7EB, 0x1F90C...0x1F9FF,
             0x1FA70...0x1FAFF, 0x20000...0x2FFFD, 0x30000...0x3FFFD:
            return true
        default:
            return false
        }
    }
}

/// What the document knows about a line's content without laying it out.
nonisolated struct LineTextInfo: Sendable, Equatable {
    /// The content's length in UTF-16 code units.
    var utf16Count: Int
    /// The content's display width, unwrapped, at the document's tab size.
    var columns: Int
    /// Whether every scalar is printable ASCII (one column, one code unit),
    /// so columns and offsets are the same.
    var isSimple: Bool
    /// The columns of the content's leading spaces and tabs.
    var leadingColumns: Int

    /// How much further in than the leading spaces and tabs a wrapped
    /// line's continuation lines start.
    static let continuationIndent = 2

    static let empty = LineTextInfo(utf16Count: 0, columns: 0, isSimple: true)

    init(utf16Count: Int, columns: Int, isSimple: Bool, leadingColumns: Int = 0) {
        self.utf16Count = utf16Count
        self.columns = columns
        self.isSimple = isSimple
        self.leadingColumns = leadingColumns
    }

    /// Measures `text`, skipping its first scalar (a diff line's marker)
    /// when asked.
    init(_ text: String, skippingFirstScalar: Bool, tabSize: Int) {
        // The fast path: printable ASCII, one byte per column.
        let fast = text.utf8.withContiguousStorageIfAvailable { bytes -> (count: Int, leading: Int)? in
            let start = skippingFirstScalar && !bytes.isEmpty ? 1 : 0
            var leading = 0
            var isLeading = true
            for index in start..<bytes.count {
                let byte = bytes[index]
                if byte >= 0x7F || byte < 0x20 {
                    return nil
                }
                if isLeading {
                    if byte == 0x20 {
                        leading += 1
                    } else {
                        isLeading = false
                    }
                }
            }
            return (bytes.count - start, leading)
        }
        if let measured = fast ?? nil {
            self.init(utf16Count: measured.count, columns: measured.count, isSimple: true, leadingColumns: measured.leading)
            return
        }
        var utf16Count = 0
        var columns = 0
        var isSimple = true
        var leadingColumns = 0
        var isLeading = true
        var isFirst = skippingFirstScalar
        for scalar in text.unicodeScalars {
            if isFirst {
                isFirst = false
                continue
            }
            utf16Count += scalar.utf16.count
            if scalar == "\t" {
                isSimple = false
                columns += tabSize - columns % tabSize
            } else {
                if scalar.value < 0x20 || scalar.value >= 0x7F {
                    isSimple = false
                }
                columns += DisplayColumns.width(of: scalar)
            }
            if isLeading {
                if scalar == " " || scalar == "\t" {
                    leadingColumns = columns
                } else {
                    isLeading = false
                }
            }
        }
        self.init(utf16Count: utf16Count, columns: columns, isSimple: isSimple, leadingColumns: leadingColumns)
    }

    /// The column a wrapped line's continuation lines start at: under its
    /// first character that isn't a space or tab, `continuationIndent`
    /// further in, and no more than halfway across.
    func hangingIndent(columnsPerLine: Int) -> Int {
        min(leadingColumns + Self.continuationIndent, max(columnsPerLine, 1) / 2)
    }

    /// The number of visual lines at `columnsPerLine` columns, when that
    /// can be known without laying the line out; nil when the line needs
    /// laying out (it wraps and has tabs or wide characters).
    func visualLineCount(columnsPerLine: Int) -> Int? {
        let columnsPerLine = max(columnsPerLine, 1)
        if columns <= columnsPerLine {
            return 1
        }
        guard isSimple else {
            return nil
        }
        let rest = columnsPerLine - hangingIndent(columnsPerLine: columnsPerLine)
        return 1 + (columns - columnsPerLine + rest - 1) / rest
    }

    /// Exact visual line count for any line (including tabs, wide characters,
    /// and RTL) without allocating a full `LineLayout`.
    func visualLineCount(of text: String, skippingFirstScalar: Bool, tabSize: Int, columnsPerLine: Int) -> Int {
        if let fast = visualLineCount(columnsPerLine: columnsPerLine) {
            return fast
        }
        let columnsPerLine = max(columnsPerLine, 1)
        let indent = hangingIndent(columnsPerLine: columnsPerLine)
        var visualLines = 1
        var column = 0
        var lineStart = 0
        var isFirst = skippingFirstScalar
        for scalar in text.unicodeScalars {
            if isFirst {
                isFirst = false
                continue
            }
            let isTab = scalar == "\t"
            var width = isTab ? tabSize - column % tabSize : DisplayColumns.width(of: scalar)
            if width > 0, column > lineStart, column + width > columnsPerLine {
                if isTab, column < columnsPerLine {
                    width = columnsPerLine - column
                } else {
                    visualLines += 1
                    column = indent
                    lineStart = indent
                    if isTab {
                        width = max(min(tabSize - column % tabSize, columnsPerLine - column), 1)
                    }
                }
            }
            column += width
        }
        return visualLines
    }
}

/// One line's content laid out at a number of columns per visual line.
nonisolated struct LineLayout: Sendable {
    /// A run of code units drawn together.
    struct Run: Sendable, Equatable {
        /// The code units, in the content.
        var range: Range<Int>
        /// The run's first column in its visual line (a continuation line's
        /// count from the line's left edge, past the hanging indent).
        var column: Int
        /// Whether every scalar of the run is printable ASCII, so it can be
        /// drawn as one line of text (each code unit one column).
        var isSimple: Bool
        /// Whether the run reads right to left: drawn as one line of text,
        /// laid out right to left in its columns.
        var isRightToLeft = false
        /// The columns a right-to-left run takes.
        var columns = 0
        /// Whether only spaces and tabs follow a right-to-left run on its
        /// visual line.
        var endsLine = false
    }

    let columnsPerLine: Int
    /// The column continuation lines start at: the line's hanging indent
    /// (0 when it doesn't wrap).
    let indent: Int
    let utf16Count: Int
    let isSimple: Bool
    /// The first code unit of each visual line.
    private(set) var lineStarts: [Int]
    /// The column after the last character of each visual line (laid-out
    /// lines only).
    private var lineEndColumns: [Int] = []
    /// Each code unit's column in its visual line, from its left edge (a
    /// trailing surrogate repeats its lead's), and its width (0 for a
    /// trailing surrogate); laid-out lines only.
    private var columnOfUnit: [Int32] = []
    private var widthOfUnit: [Int8] = []
    /// The code units that are tabs.
    private var tabUnits: Set<Int> = []
    /// Each code unit's bidirectional level (`BidiLevels`), a visual line's
    /// trailing spaces at 0; empty when nothing reads right to left.
    private var levelOfUnit: [UInt8] = []

    /// Whether any of the line reads right to left.
    var hasRightToLeft: Bool {
        !levelOfUnit.isEmpty
    }

    /// The number of visual lines.
    var visualLineCount: Int {
        lineStarts.count
    }

    /// Lays out `text` (skipping a diff line's marker when asked) at
    /// `columnsPerLine` columns per visual line (`Int.max` not to wrap),
    /// its continuation lines starting at its hanging indent.
    init(_ text: String, skippingFirstScalar: Bool, info: LineTextInfo, tabSize: Int, columnsPerLine: Int) {
        let columnsPerLine = max(columnsPerLine, 1)
        self.columnsPerLine = columnsPerLine
        let indent = info.columns > columnsPerLine ? info.hangingIndent(columnsPerLine: columnsPerLine) : 0
        self.indent = indent
        utf16Count = info.utf16Count
        isSimple = info.isSimple
        if info.isSimple {
            var starts = [0]
            var start = columnsPerLine
            while start < info.utf16Count {
                starts.append(start)
                start += columnsPerLine - indent
            }
            lineStarts = starts
            return
        }

        var columns = [Int32](repeating: 0, count: info.utf16Count)
        var widths = [Int8](repeating: 0, count: info.utf16Count)
        var tabs = Set<Int>()
        var starts = [0]
        var endColumns: [Int] = []
        var column = 0
        // The column the visual line being laid out starts at.
        var lineStart = 0
        var offset = 0
        var isFirst = skippingFirstScalar
        var mayReadRightToLeft = false
        for scalar in text.unicodeScalars {
            if isFirst {
                isFirst = false
                continue
            }
            if scalar.value >= 0x0590, BidiLevels.isRightToLeftScript(scalar.value) {
                mayReadRightToLeft = true
            }
            let isTab = scalar == "\t"
            var width = isTab ? tabSize - column % tabSize : DisplayColumns.width(of: scalar)
            if width > 0, column > lineStart, column + width > columnsPerLine {
                if isTab, column < columnsPerLine {
                    // A tab stops at the end of the line.
                    width = columnsPerLine - column
                } else {
                    endColumns.append(column)
                    starts.append(offset)
                    column = indent
                    lineStart = indent
                    if isTab {
                        width = max(min(tabSize - column % tabSize, columnsPerLine - column), 1)
                    }
                }
            }
            if isTab {
                tabs.insert(offset)
            }
            let units = scalar.utf16.count
            for unit in 0..<units where offset + unit < columns.count {
                columns[offset + unit] = Int32(column)
                widths[offset + unit] = unit == 0 ? Int8(clamping: width) : 0
            }
            column += width
            offset += units
        }
        endColumns.append(column)
        lineStarts = starts
        lineEndColumns = endColumns
        columnOfUnit = columns
        widthOfUnit = widths
        tabUnits = tabs
        if mayReadRightToLeft {
            levelOfUnit = Self.levels(of: text, skippingFirstScalar: skippingFirstScalar, utf16Count: info.utf16Count, lineStarts: starts)
        }
    }

    /// Each code unit's bidirectional level, with the spaces that end a
    /// visual line at 0 (they stay where the line ends); empty when nothing
    /// reads right to left.
    private static func levels(of text: String, skippingFirstScalar: Bool, utf16Count: Int, lineStarts: [Int]) -> [UInt8] {
        let scalars = Array(text.unicodeScalars.dropFirst(skippingFirstScalar ? 1 : 0))
        guard let scalarLevels = BidiLevels.resolve(scalars) else {
            return []
        }
        var levels = [UInt8](repeating: 0, count: utf16Count)
        var isSpace = [Bool](repeating: false, count: utf16Count)
        var offset = 0
        for (index, scalar) in scalars.enumerated() {
            for unit in 0..<scalar.utf16.count where offset + unit < utf16Count {
                levels[offset + unit] = scalarLevels[index]
                isSpace[offset + unit] = scalar.properties.isWhitespace
            }
            offset += scalar.utf16.count
        }
        for (line, start) in lineStarts.enumerated() {
            var end = (line + 1 < lineStarts.count ? lineStarts[line + 1] : utf16Count) - 1
            while end >= start, isSpace[end] {
                levels[end] = 0
                end -= 1
            }
        }
        return levels.contains(where: { $0 > 0 }) ? levels : []
    }

    /// The code units of a visual line.
    func range(ofVisualLine line: Int) -> Range<Int> {
        guard line >= 0, line < lineStarts.count else {
            return utf16Count..<utf16Count
        }
        let end = line + 1 < lineStarts.count ? lineStarts[line + 1] : utf16Count
        return lineStarts[line]..<end
    }

    /// The column a visual line starts at: 0 for the first, the hanging
    /// indent for the rest.
    func startColumn(ofVisualLine line: Int) -> Int {
        line > 0 ? indent : 0
    }

    /// The visual line holding a code unit offset; the end of the content is
    /// on the last line, and an offset where a line wraps starts the next.
    func visualLine(of offset: Int) -> Int {
        if offset >= utf16Count {
            return lineStarts.count - 1
        }
        if isSimple {
            let offset = max(offset, 0)
            guard offset >= columnsPerLine else {
                return 0
            }
            return min(1 + (offset - columnsPerLine) / (columnsPerLine - indent), lineStarts.count - 1)
        }
        var low = 0
        var high = lineStarts.count - 1
        while low < high {
            let middle = (low + high + 1) / 2
            if lineStarts[middle] <= offset {
                low = middle
            } else {
                high = middle - 1
            }
        }
        return low
    }

    /// The column of a code unit offset in its visual line (the end of the
    /// content is the column after its last character).
    func column(of offset: Int) -> Int {
        let line = visualLine(of: offset)
        if isSimple {
            return min(offset, utf16Count) - lineStarts[line] + startColumn(ofVisualLine: line)
        }
        if offset >= utf16Count {
            return lineEndColumns[lineEndColumns.count - 1]
        }
        return Int(columnOfUnit[max(offset, 0)])
    }

    /// The column after the last character of a visual line.
    func endColumn(ofVisualLine line: Int) -> Int {
        if isSimple {
            guard line >= 0, line < lineStarts.count else {
                return 0
            }
            return range(ofVisualLine: line).count + startColumn(ofVisualLine: line)
        }
        guard line >= 0, line < lineEndColumns.count else {
            return 0
        }
        return lineEndColumns[line]
    }

    /// The code unit offset nearest a column of a visual line: the boundary
    /// before the character there, or after it when the column is past the
    /// character's middle (when `rounding`).
    func offset(atVisualLine line: Int, column: Double, rounding: Bool = true) -> Int {
        let line = min(max(line, 0), lineStarts.count - 1)
        let range = range(ofVisualLine: line)
        if isSimple {
            // Columns in the hanging indent are the line's start.
            let column = max(column - Double(startColumn(ofVisualLine: line)), 0)
            let target = rounding ? Int(column.rounded()) : Int(column.rounded(.down))
            return min(range.lowerBound + target, range.upperBound)
        }
        var offset = range.lowerBound
        while offset < range.upperBound {
            let width = Double(widthOfUnit[offset])
            if width == 0 {
                offset += 1
                continue
            }
            let start = Double(columnOfUnit[offset])
            let threshold = rounding ? start + width / 2 : start + width
            if column < threshold {
                return offset
            }
            offset += 1
            // Past a trailing surrogate and the zero-width scalars after it.
            while offset < range.upperBound, widthOfUnit[offset] == 0 {
                offset += 1
            }
        }
        return range.upperBound
    }

    /// The runs of a visual line: split at tabs (drawn as space), where
    /// characters stop or start being printable ASCII, and around text that
    /// reads right to left.
    func runs(ofVisualLine line: Int, units: [UInt16]) -> [Run] {
        let range = range(ofVisualLine: line)
        guard !range.isEmpty else {
            return []
        }
        if isSimple {
            return [Run(range: range, column: startColumn(ofVisualLine: line), isSimple: true)]
        }
        var runs: [Run] = []
        var runStart = range.lowerBound
        var runIsSimple = true
        var offset = range.lowerBound
        while offset < range.upperBound {
            if hasRightToLeft, levelOfUnit[offset] > 0 {
                if runStart < offset {
                    runs.append(Run(range: runStart..<offset, column: Int(columnOfUnit[runStart]), isSimple: runIsSimple))
                }
                var end = offset
                while end < range.upperBound, levelOfUnit[end] > 0 {
                    end += 1
                }
                let column = Int(columnOfUnit[offset])
                let columnAfter = end < range.upperBound ? Int(columnOfUnit[end]) : endColumn(ofVisualLine: line)
                let endsLine = (end..<range.upperBound).allSatisfy { $0 < units.count && (units[$0] == 0x20 || units[$0] == 0x09) }
                runs.append(Run(range: offset..<end, column: column, isSimple: false, isRightToLeft: true, columns: columnAfter - column, endsLine: endsLine))
                offset = end
                runStart = end
                runIsSimple = true
                continue
            }
            if tabUnits.contains(offset) || (offset < units.count && units[offset] < 0x20) {
                // Tabs and control characters draw as space.
                if runStart < offset {
                    runs.append(Run(range: runStart..<offset, column: Int(columnOfUnit[runStart]), isSimple: runIsSimple))
                }
                offset += 1
                runStart = offset
                runIsSimple = true
                continue
            }
            let unit = offset < units.count ? units[offset] : 0
            let simple = unit >= 0x20 && unit < 0x7F
            if offset == runStart {
                runIsSimple = simple
            } else if simple != runIsSimple, widthOfUnit[offset] != 0 {
                runs.append(Run(range: runStart..<offset, column: Int(columnOfUnit[runStart]), isSimple: runIsSimple))
                runStart = offset
                runIsSimple = simple
            } else if !simple {
                runIsSimple = false
            }
            offset += 1
        }
        if runStart < range.upperBound {
            runs.append(Run(range: runStart..<range.upperBound, column: Int(columnOfUnit[runStart]), isSimple: runIsSimple))
        }
        return runs
    }

    /// A code unit's column in its visual line, and its width.
    func placement(of offset: Int) -> (column: Int, width: Int) {
        if isSimple {
            return (column(of: offset), 1)
        }
        guard offset >= 0, offset < columnOfUnit.count else {
            return (0, 0)
        }
        return (Int(columnOfUnit[offset]), Int(widthOfUnit[offset]))
    }

    /// Whether a code unit is a tab.
    func isTab(_ offset: Int) -> Bool {
        tabUnits.contains(offset)
    }
}
