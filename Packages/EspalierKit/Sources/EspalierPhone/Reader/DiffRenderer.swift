// Draws a file's rows: the band of a changed line, its number and marker,
// what changed inside it, and its code in color. A row's text is laid out
// once and kept while it's near the screen; that can happen on any thread,
// ahead of the scroll.

import CoreText
import EspalierLink
import EspalierPhoneDesign
import Foundation

/// The look rows are drawn in.
nonisolated struct DiffStyle: Sendable, Hashable {
    var theme: Theme
    var isDark: Bool

    func cg(_ color: ThemeColor, _ alpha: Double = 1) -> CGColor {
        color[isDark].opacity(alpha).cgColor
    }
}

/// The columns beside the code.
nonisolated struct DiffColumns: Sendable, Hashable {
    /// Where the numbers end.
    let number: CGFloat
    /// The marker's column, up to the code.
    let marker: CGFloat
    /// Right of the code.
    static let trailing: CGFloat = 8

    var code: CGFloat { number + marker }

    /// - Parameter lastNumber: The greatest line number to fit.
    init(fontSize: CGFloat, lastNumber: Int) {
        let digits = CGFloat(String(max(lastNumber, 1)).count)
        let scale = fontSize / 12.6
        number = max(30 * scale, digits * Self.numberSize(fontSize) * 0.6 + 8)
        marker = 20 * scale
    }

    static func numberSize(_ fontSize: CGFloat) -> CGFloat {
        fontSize * 11.5 / 12.6
    }
}

/// A row's text, laid out.
nonisolated final class RenderedRow: @unchecked Sendable {
    struct Fragment {
        let range: Range<Int>
        let line: CTLine
        /// Where its text starts, past the start of the code.
        let x: CGFloat
    }

    let display: DisplayLine
    let fragments: [Fragment]

    init(display: DisplayLine, fragments: [Fragment]) {
        self.display = display
        self.fragments = fragments
    }
}

nonisolated final class DiffRenderer: @unchecked Sendable {
    let rows: DiffRows
    let style: DiffStyle
    let columns: DiffColumns
    /// `NSCache` is safe from any thread, and a row, once made, never
    /// changes.
    private let rendered = NSCache<NSNumber, RenderedRow>()

    init(rows: DiffRows, style: DiffStyle, columns: DiffColumns) {
        self.rows = rows
        self.style = style
        self.columns = columns
        rendered.countLimit = 600
    }

    /// Lays out rows ahead of drawing them.
    func prepare(_ range: Range<Int>) {
        for row in range {
            _ = render(row)
        }
    }

    // MARK: Text

    /// A line's row, laid out; nil for the other rows.
    func render(_ row: Int) -> RenderedRow? {
        guard let line = rows.line(row) else {
            return nil
        }
        let key = NSNumber(value: row)
        if let made = rendered.object(forKey: key) {
            return made
        }
        let display = DisplayLine(line.text)
        let string = NSMutableAttributedString(string: display.text, attributes: [
            Self.fontKey: rows.metrics.font,
            Self.colorKey: style.cg(style.theme.text),
        ])
        for token in line.tokens {
            if let range = display.displayRange(token.range) {
                string.addAttribute(Self.colorKey, value: style.cg(style.theme.token(token.kind)), range: NSRange(range))
            }
        }
        let hang = CGFloat(rows.metrics.hang(display)) * rows.metrics.column
        let fragments = rows.fragments(row, display).enumerated().map { index, range in
            RenderedRow.Fragment(
                range: range,
                line: CTLineCreateWithAttributedString(string.attributedSubstring(from: NSRange(range))),
                x: index == 0 ? 0 : hang
            )
        }
        let made = RenderedRow(display: display, fragments: fragments)
        rendered.setObject(made, forKey: key)
        return made
    }

    private static let fontKey = NSAttributedString.Key(kCTFontAttributeName as String)
    private static let colorKey = NSAttributedString.Key(kCTForegroundColorAttributeName as String)

    // MARK: Drawing

    /// Draws the rows between two heights. The context's origin is the top
    /// left of the rows, and its y grows down.
    func draw(from minY: CGFloat, to maxY: CGFloat, in context: CGContext, width: CGFloat) {
        context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        for row in rows(from: minY, to: maxY) {
            let frame = CGRect(x: 0, y: rows.tops[row], width: width, height: rows.tops[row + 1] - rows.tops[row])
            draw(row, in: context, frame, minY..<maxY)
        }
    }

    /// The rows that reach between two heights.
    func rows(from minY: CGFloat, to maxY: CGFloat) -> Range<Int> {
        guard minY < maxY, maxY > 0, minY < rows.height, let first = rows.row(at: minY), let last = rows.row(at: maxY) else {
            return 0..<0
        }
        return first..<(rows.tops[last] < maxY ? last + 1 : last)
    }

    private func draw(_ row: Int, in context: CGContext, _ frame: CGRect, _ visible: Range<CGFloat>) {
        let theme = style.theme
        let lineHeight = rows.metrics.lineHeight
        switch rows.rows[row] {
        case .hunk(let hunk):
            fill(context, frame, theme.hunk)
            drawNote(rows.content.hunks[hunk].header, theme.text2, in: context, frame, x: columns.code + 2)
        case .noNewline(let kind):
            fillBand(kind, context, frame)
            drawNote("No newline at end of file", theme.text3, in: context, frame, x: columns.code)
        case .hiddenCharacters:
            fill(context, frame, theme.modified.alpha(0.14, 0.14))
            for (index, text) in ["Contains hidden bidirectional Unicode", "characters that may alter text order."].enumerated() {
                drawNote(text, theme.modified, in: context, CGRect(x: 0, y: frame.minY + 8 + CGFloat(index) * lineHeight, width: frame.width, height: lineHeight), x: 15)
            }
        case .omitted(let count):
            drawNote("\(count.formatted()) more \(count == 1 ? "line" : "lines") on your Mac", theme.text2, in: context, frame, x: columns.code)
        case .line:
            guard let line = rows.line(row), let text = render(row) else {
                return
            }
            fillBand(line.kind, context, frame)
            drawChanged(line, text, in: context, frame)
            drawGutter(line, in: context, frame)
            for (index, fragment) in text.fragments.enumerated() {
                let top = frame.minY + CGFloat(index) * lineHeight
                guard top < visible.upperBound, top + lineHeight > visible.lowerBound else {
                    continue
                }
                context.textPosition = CGPoint(x: columns.code + fragment.x, y: top + baseline)
                CTLineDraw(fragment.line, context)
            }
        }
    }

    /// From a line's top to its baseline.
    private var baseline: CGFloat {
        Self.baseline(rows.metrics.font, rows.metrics.lineHeight)
    }

    private static func baseline(_ font: CTFont, _ height: CGFloat) -> CGFloat {
        let ascent = CTFontGetAscent(font)
        return ((height - ascent - CTFontGetDescent(font)) / 2 + ascent).rounded()
    }

    private func fill(_ context: CGContext, _ frame: CGRect, _ color: ThemeColor) {
        context.setFillColor(style.cg(color))
        context.fill(frame)
    }

    private func fillBand(_ kind: LinkLine.Kind, _ context: CGContext, _ frame: CGRect) {
        switch kind {
        case .context: break
        case .added: fill(context, frame, style.theme.added.alpha(0.10, 0.10))
        case .deleted: fill(context, frame, style.theme.deleted.alpha(0.09, 0.10))
        }
    }

    /// The parts of a line that changed, on a stronger tint.
    private func drawChanged(_ line: LinkLine, _ text: RenderedRow, in context: CGContext, _ frame: CGRect) {
        guard line.kind != .context, !line.changed.isEmpty else {
            return
        }
        context.setFillColor(style.cg(line.kind == .added ? style.theme.added.alpha(0.27, 0.26) : style.theme.deleted.alpha(0.24, 0.24)))
        for range in line.changed.compactMap(text.display.displayRange) {
            for rect in rects(range, in: text) {
                context.addPath(CGPath(roundedRect: rect.offsetBy(dx: 0, dy: frame.minY), cornerWidth: min(4, rect.width / 2), cornerHeight: 4, transform: nil))
            }
        }
        context.fillPath()
    }

    private func drawGutter(_ line: LinkLine, in context: CGContext, _ frame: CGRect) {
        let color: ThemeColor = switch line.kind {
        case .context: style.theme.text3
        case .added: style.theme.added
        case .deleted: style.theme.deleted
        }
        let y = frame.minY + baseline
        if let number = line.newNumber ?? line.oldNumber {
            let size = DiffColumns.numberSize(rows.metrics.fontSize)
            let text = label(String(number), size: size, style.cg(color, line.kind == .context ? 1 : 0.75))
            context.textPosition = CGPoint(x: columns.number - CTLineGetTypographicBounds(text, nil, nil, nil), y: y)
            CTLineDraw(text, context)
        }
        if line.kind != .context {
            let text = label(line.kind == .added ? "+" : "\u{2212}", size: rows.metrics.fontSize, style.cg(color))
            context.textPosition = CGPoint(x: columns.number + (columns.marker - CTLineGetTypographicBounds(text, nil, nil, nil)) / 2, y: y)
            CTLineDraw(text, context)
        }
    }

    private func label(_ text: String, size: CGFloat, _ color: CGColor) -> CTLine {
        CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [Self.fontKey: PhoneFonts.code(size: size), Self.colorKey: color]))
    }

    /// A row's one line of text, cut off with an ellipsis where it doesn't
    /// fit.
    private func drawNote(_ text: String, _ color: ThemeColor, in context: CGContext, _ frame: CGRect, x: CGFloat) {
        let whole = label(text, size: rows.metrics.fontSize, style.cg(color))
        let room = Double(frame.width - x - 12)
        let line = CTLineCreateTruncatedLine(whole, room, .end, label("\u{2026}", size: rows.metrics.fontSize, style.cg(color))) ?? whole
        context.textPosition = CGPoint(x: x, y: frame.minY + Self.baseline(rows.metrics.font, frame.height))
        CTLineDraw(line, context)
    }

    // MARK: Places in the text

    /// The rectangles a range of a line's display text covers, from the
    /// row's top left.
    func rects(_ range: Range<Int>, in text: RenderedRow) -> [CGRect] {
        text.fragments.enumerated().compactMap { index, fragment in
            let part = range.clamped(to: fragment.range)
            guard !part.isEmpty else {
                return nil
            }
            let start = x(part.lowerBound, in: fragment)
            let end = x(part.upperBound, in: fragment)
            return CGRect(x: min(start, end), y: CGFloat(index) * rows.metrics.lineHeight, width: abs(end - start), height: rows.metrics.lineHeight)
        }
    }

    /// Where the caret before an offset is, in its row.
    func caret(_ offset: Int, row: Int) -> CGRect {
        guard let text = render(row) else {
            return .zero
        }
        // At a wrap, the caret is at the start of the next line.
        let index = text.fragments.lastIndex { $0.range.lowerBound <= offset } ?? 0
        return CGRect(x: x(offset, in: text.fragments[index]) - 1, y: CGFloat(index) * rows.metrics.lineHeight, width: 2, height: rows.metrics.lineHeight)
    }

    /// The offset nearest a point in a row.
    func offset(at point: CGPoint, row: Int) -> Int {
        guard let text = render(row), !text.fragments.isEmpty else {
            return 0
        }
        let index = min(max(Int(point.y / rows.metrics.lineHeight), 0), text.fragments.count - 1)
        let fragment = text.fragments[index]
        let found = CTLineGetStringIndexForPosition(fragment.line, CGPoint(x: point.x - columns.code - fragment.x, y: 0))
        return fragment.range.lowerBound + min(max(found, 0), fragment.range.count)
    }

    private func x(_ offset: Int, in fragment: RenderedRow.Fragment) -> CGFloat {
        columns.code + fragment.x + CTLineGetOffsetForStringIndex(fragment.line, offset - fragment.range.lowerBound, nil)
    }
}
