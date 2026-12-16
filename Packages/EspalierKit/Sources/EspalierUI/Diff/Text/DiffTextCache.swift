// Text prepared for drawing, kept between draws. Rows redraw often (the
// pointer over a block, the selection, the cursor), so each line's Core Text
// lines are built once per width, color, and token generation, as are line
// numbers and hunk headers. The cache empties when the document, tokens,
// font, wrap width, or appearance change. A run that reads right to left is
// one line Core Text orders and joins, at its own width in the columns the
// run takes: centered in them, from their left edge when it ends its visual
// line, and narrowed to fit when it's wider than they are.

import AppKit
import GitKit

/// Core Text lines ready to draw.
@MainActor
final class DiffTextCache {
    /// A run of a visual line.
    struct Run {
        let line: CTLine
        /// The code units, in the content.
        let range: Range<Int>
        /// Its first column in the visual line.
        let column: Int
        /// Drawn as one line (printable ASCII), or glyph by glyph.
        let isSimple: Bool
        /// Reads right to left: drawn as one line, in the run's columns.
        var isRightToLeft = false
        /// The columns a right-to-left run takes.
        var columns = 0
        /// Whether a right-to-left run ends its visual line.
        var endsLine = false
        /// A right-to-left run's line's width.
        var width: CGFloat = 0

        /// Where a right-to-left run's line is drawn: how far from its
        /// columns' left edge, and how much narrower than it is.
        func placement(characterWidth: CGFloat) -> (offset: CGFloat, scale: CGFloat) {
            let space = CGFloat(columns) * characterWidth
            let scale = width > space && width > 0 ? space / width : 1
            return (endsLine ? 0 : (space - width * scale) / 2, scale)
        }

        /// The code unit offset, in the content, at `x` of a right-to-left
        /// run's line.
        func offset(atX x: CGFloat) -> Int {
            let index = CTLineGetStringIndexForPosition(line, CGPoint(x: x, y: 0))
            return range.lowerBound + min(max(index, 0), range.count)
        }

        /// Where the code units of `part` (in the content) are drawn in a
        /// right-to-left run's line: the extents of their glyphs, merged
        /// where they touch.
        func extents(of part: Range<Int>) -> [ClosedRange<CGFloat>] {
            guard let glyphRuns = CTLineGetGlyphRuns(line) as? [CTRun] else {
                return []
            }
            var extents: [ClosedRange<CGFloat>] = []
            for glyphRun in glyphRuns {
                let count = CTRunGetGlyphCount(glyphRun)
                guard count > 0 else {
                    continue
                }
                var indices = [CFIndex](repeating: 0, count: count)
                var advances = [CGSize](repeating: .zero, count: count)
                var positions = [CGPoint](repeating: .zero, count: count)
                CTRunGetStringIndices(glyphRun, CFRange(location: 0, length: count), &indices)
                CTRunGetAdvances(glyphRun, CFRange(location: 0, length: count), &advances)
                CTRunGetPositions(glyphRun, CFRange(location: 0, length: count), &positions)
                // A run's positions and advances are in its text matrix's
                // space: a fallback font drawn larger has its scale there.
                let scale = CTRunGetTextMatrix(glyphRun).a
                for glyph in 0..<count where advances[glyph].width > 0 && part.contains(range.lowerBound + indices[glyph]) {
                    let x = positions[glyph].x * scale
                    extents.append(x...(x + advances[glyph].width * scale))
                }
            }
            extents.sort { $0.lowerBound < $1.lowerBound }
            var merged: [ClosedRange<CGFloat>] = []
            for extent in extents {
                if let last = merged.last, extent.lowerBound <= last.upperBound + 0.5 {
                    merged[merged.count - 1] = last.lowerBound...max(last.upperBound, extent.upperBound)
                } else {
                    merged.append(extent)
                }
            }
            return merged
        }
    }

    /// A line's text: its visual lines' runs.
    final class PreparedText {
        let visualLines: [[Run]]

        init(visualLines: [[Run]]) {
            self.visualLines = visualLines
        }
    }

    private struct Key: Hashable {
        let line: Int
        let columnsPerLine: Int
    }

    private struct NumberKey: Hashable {
        let number: Int
        let color: ObjectIdentifier
    }

    private struct MarkerKey: Hashable {
        let marker: String
        let bold: Bool
    }

    private var texts: [Key: PreparedText] = [:]
    private var previousTexts: [Key: PreparedText] = [:]
    private var numbers: [NumberKey: CTLine] = [:]
    private var previousNumbers: [NumberKey: CTLine] = [:]
    private var markers: [MarkerKey: CTLine] = [:]
    /// Hunk headers' lines, by the document line they show.
    private var headers: [Int: CTLine] = [:]
    private var previousHeaders: [Int: CTLine] = [:]
    private var appearance: AppearanceVariant?
    /// The look the colors and fonts are in.
    private var look: Look?
    private static let limit = 1_500

    /// Forgets everything (new document, tokens, font, or width).
    func reset() {
        texts.removeAll(keepingCapacity: true)
        previousTexts.removeAll(keepingCapacity: true)
        numbers.removeAll(keepingCapacity: true)
        previousNumbers.removeAll(keepingCapacity: true)
        markers.removeAll(keepingCapacity: true)
        headers.removeAll(keepingCapacity: true)
        previousHeaders.removeAll(keepingCapacity: true)
    }

    /// Forgets everything when the appearance or the look changed (colors
    /// and fonts are baked).
    func use(_ appearance: AppearanceVariant) {
        if self.appearance != appearance || look != Look.current {
            self.appearance = appearance
            look = Look.current
            reset()
        }
    }

    /// A line's text laid out at `layout`, with syntax colors (a line left
    /// out of the commit keeps them; it fades as it's drawn).
    func text(
        line index: Int,
        documentLine: DocumentLine,
        layout: LineLayout,
        tokens: [SyntaxToken]?,
        font: NSFont
    ) -> PreparedText {
        let key = Key(line: index, columnsPerLine: layout.columnsPerLine)
        if let prepared = texts[key] {
            return prepared
        }
        if let prepared = previousTexts[key] {
            texts[key] = prepared
            return prepared
        }
        let utf16Count = documentLine.info.utf16Count
        let units: [UInt16] = layout.isSimple ? [] : documentLine.contentUTF16
        let attributed = NSMutableAttributedString(
            string: documentLine.content,
            attributes: [.font: font, DiffRowRenderer.foregroundKey: Palette.text.cgColor]
        )
        if let tokens {
            for token in tokens where token.style != .plain {
                let lower = max(token.range.lowerBound, 0)
                let upper = min(token.range.upperBound, utf16Count)
                guard lower < upper else {
                    continue
                }
                attributed.addAttribute(
                    DiffRowRenderer.foregroundKey,
                    value: TokenTheme.color(for: token.style).cgColor,
                    range: NSRange(location: lower, length: upper - lower)
                )
            }
        }
        var visualLines: [[Run]] = []
        visualLines.reserveCapacity(layout.visualLineCount)
        for visualLine in 0..<layout.visualLineCount {
            visualLines.append(layout.runs(ofVisualLine: visualLine, units: units).map { run in
                let substring = attributed.attributedSubstring(from: NSRange(location: run.range.lowerBound, length: run.range.count))
                guard run.isRightToLeft else {
                    return Run(line: CTLineCreateWithAttributedString(substring), range: run.range, column: run.column, isSimple: run.isSimple)
                }
                let rightToLeft = NSMutableAttributedString(attributedString: substring)
                rightToLeft.addAttribute(Self.paragraphStyleKey, value: Self.rightToLeftStyle, range: NSRange(location: 0, length: rightToLeft.length))
                let line = CTLineCreateWithAttributedString(rightToLeft)
                return Run(
                    line: line,
                    range: run.range,
                    column: run.column,
                    isSimple: false,
                    isRightToLeft: true,
                    columns: run.columns,
                    endsLine: run.endsLine,
                    width: CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
                )
            })
        }
        let prepared = PreparedText(visualLines: visualLines)
        if texts.count >= Self.limit {
            previousTexts = texts
            texts.removeAll(keepingCapacity: true)
        }
        texts[key] = prepared
        return prepared
    }

    private static let paragraphStyleKey = NSAttributedString.Key(kCTParagraphStyleAttributeName as String)

    /// A paragraph that reads right to left, as a right-to-left run does
    /// whatever it starts with.
    private static let rightToLeftStyle: CTParagraphStyle = {
        var direction = CTWritingDirection.rightToLeft
        return withUnsafePointer(to: &direction) { value in
            var setting = CTParagraphStyleSetting(spec: .baseWritingDirection, valueSize: MemoryLayout<CTWritingDirection>.size, value: value)
            return CTParagraphStyleCreate(&setting, 1)
        }
    }()

    /// The "+" or "−" marker, bold under Increase Contrast.
    func marker(_ marker: String, color: NSColor, bold: Bool, fontSize: CGFloat) -> CTLine {
        let key = MarkerKey(marker: marker, bold: bold)
        if let line = markers[key] {
            return line
        }
        let font = AppKitTypography.code(size: fontSize, weight: bold ? .bold : .regular)
        let line = CTLineCreateWithAttributedString(NSAttributedString(
            string: marker,
            attributes: [.font: font, DiffRowRenderer.foregroundKey: color.cgColor]
        ))
        markers[key] = line
        return line
    }

    /// A line number in `color`.
    func number(_ number: Int, color: NSColor, font: NSFont) -> CTLine {
        let key = NumberKey(number: number, color: ObjectIdentifier(color))
        if let line = numbers[key] {
            return line
        }
        if let line = previousNumbers[key] {
            numbers[key] = line
            return line
        }
        let line = CTLineCreateWithAttributedString(NSAttributedString(
            string: String(number),
            attributes: [.font: font, DiffRowRenderer.foregroundKey: color.cgColor]
        ))
        if numbers.count >= Self.limit {
            previousNumbers = numbers
            numbers.removeAll(keepingCapacity: true)
        }
        numbers[key] = line
        return line
    }

    /// A hunk header's line as git wrote it ("@@ -24,9 +24,13 @@ final
    /// class ForecastService {"), in `color`.
    func header(line index: Int, text: String, color: NSColor, font: NSFont) -> CTLine {
        if let line = headers[index] {
            return line
        }
        if let line = previousHeaders[index] {
            headers[index] = line
            return line
        }
        let line = CTLineCreateWithAttributedString(NSAttributedString(
            string: text,
            attributes: [.font: font, DiffRowRenderer.foregroundKey: color.cgColor]
        ))
        if headers.count >= Self.limit {
            previousHeaders = headers
            headers.removeAll(keepingCapacity: true)
        }
        headers[index] = line
        return line
    }
}
