// A diff's line as it's drawn: its tabs as spaces to the next stop and its
// control characters visible, with where each part of the Mac's line went.
// Offsets are UTF-16 code units, as the Mac's ranges are.

import EspalierLink
import Foundation

nonisolated struct DisplayLine: Sendable, Equatable {
    /// Columns between tab stops.
    static let tabWidth = 4

    let text: String
    let utf16Count: Int
    /// Whether every character takes one column of the code font.
    let isPlain: Bool
    /// The columns of space it starts with.
    let indent: Int
    /// The line's tabs: where each is in the line, and its spaces in
    /// `text`.
    private let tabs: [Tab]

    private struct Tab: Sendable, Equatable {
        let source: Int
        let display: Int
        let width: Int
    }

    init(_ source: String) {
        let units = source.utf16
        if units.allSatisfy({ $0 >= 0x20 && $0 < 0x7F }) {
            text = source
            utf16Count = units.count
            isPlain = true
            tabs = []
            indent = units.prefix { $0 == 0x20 }.count
            return
        }
        var text = ""
        var tabs: [Tab] = []
        var sourceOffset = 0
        var displayOffset = 0
        var column = 0
        var isPlain = true
        for scalar in source.unicodeScalars {
            switch scalar.value {
            case 0x09:
                let width = Self.tabWidth - column % Self.tabWidth
                tabs.append(Tab(source: sourceOffset, display: displayOffset, width: width))
                text += String(repeating: " ", count: width)
                displayOffset += width
                sourceOffset += 1
                column += width
                continue
            case ..<0x20:
                // Control Pictures has a symbol for each, one unit long too.
                text.unicodeScalars.append(Unicode.Scalar(0x2400 + scalar.value) ?? "\u{FFFD}")
                isPlain = false
            default:
                text.unicodeScalars.append(scalar)
                if scalar.value >= 0x7F {
                    isPlain = false
                }
            }
            let length = scalar.utf16.count
            sourceOffset += length
            displayOffset += length
            column += Self.columns(scalar)
        }
        self.text = text
        utf16Count = displayOffset
        self.isPlain = isPlain
        self.tabs = tabs
        indent = text.utf16.prefix { $0 == 0x20 }.count
    }

    /// About how many columns a character takes: East Asian wide ones and
    /// emoji two, combining marks none.
    private static func columns(_ scalar: Unicode.Scalar) -> Int {
        if scalar.value < 0x300 {
            return 1
        }
        switch scalar.properties.generalCategory {
        case .nonspacingMark, .enclosingMark, .format: return 0
        default: break
        }
        switch scalar.value {
        case 0x1100...0x115F, 0x2E80...0xA4CF, 0xAC00...0xD7A3, 0xF900...0xFAFF, 0xFE30...0xFE6F, 0xFF00...0xFF60, 0xFFE0...0xFFE6, 0x1F300...0x1FAFF, 0x20000...0x3FFFD:
            return 2
        default:
            return 1
        }
    }

    /// Where an offset in the Mac's line is in `text`.
    func displayOffset(_ source: Int) -> Int {
        var shift = 0
        for tab in tabs {
            guard tab.source < source else {
                break
            }
            shift += tab.width - 1
        }
        return min(source + shift, utf16Count)
    }

    /// Where an offset in `text` is in the Mac's line: one inside a tab's
    /// spaces is the tab's nearer side.
    func sourceOffset(_ display: Int) -> Int {
        var shift = 0
        for tab in tabs {
            guard tab.display < display else {
                break
            }
            if display < tab.display + tab.width {
                return display - tab.display >= tab.width - (display - tab.display) ? tab.source + 1 : tab.source
            }
            shift += tab.width - 1
        }
        return display - shift
    }

    /// A range of the Mac's line in `text`, kept inside it; nil when it's
    /// outside, or empty.
    func displayRange(_ range: LinkRange) -> Range<Int>? {
        guard range.location >= 0, range.length > 0 else {
            return nil
        }
        let start = displayOffset(range.location)
        let end = displayOffset(range.location + range.length)
        return start < end ? start..<end : nil
    }
}
