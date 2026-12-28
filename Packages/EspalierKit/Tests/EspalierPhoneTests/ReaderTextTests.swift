// Where the reader puts text: tabs and wide characters, wrapping, rows,
// selections, and the page's layout. Offsets are in UTF-16.

import CoreGraphics
import EspalierLink
import Foundation
import TestSupport
import Testing

@testable import EspalierPhone

@Suite struct ReaderTextTests {
    static let wave = "\u{1F30A}"
    static let family = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}"

    // MARK: Lines

    @Test(arguments: [
        NamedCase("no tabs", ("let a = 1", "let a = 1")),
        NamedCase("tabs go to the next stop", ("\ta\tbcd\te", "    a   bcd e")),
        NamedCase("an emoji takes two columns", ("\(wave)\tx", "\(wave)  x")),
        NamedCase("so do wide characters", ("\u{6F6E}\u{6C50}a\tx", "\u{6F6E}\u{6C50}a   x")),
        NamedCase("a combining mark takes none", ("e\u{301}\tx", "e\u{301}   x")),
        NamedCase("control characters are shown", ("a\u{1B}\u{0}b", "a\u{241B}\u{2400}b")),
    ])
    func display(_ example: NamedCase<(String, String)>) {
        let (source, drawn) = example.value
        let line = DisplayLine(source)
        #expect(Array(line.text.utf16) == Array(drawn.utf16))
        #expect(line.utf16Count == drawn.utf16.count)
        // Every place in the line is the same one once it's been drawn.
        for offset in 0...source.utf16.count {
            #expect(line.sourceOffset(line.displayOffset(offset)) == offset)
        }
    }

    @Test func aRangeAfterTabsAndEmojiIsWhereItsTextIs() throws {
        // The Mac's range of "Tide" in "\t<wave>\tTide()".
        let line = DisplayLine("\t\(Self.wave)\tTide()")
        let range = try #require(line.displayRange(LinkRange(location: 4, length: 4)))
        #expect((line.text as NSString).substring(with: NSRange(range)) == "Tide")
    }

    @Test(arguments: [LinkRange(location: 40, length: 2), LinkRange(location: 2, length: 0), LinkRange(location: -1, length: 3)])
    func aRangeOutsideTheLineIsNone(_ range: LinkRange) {
        #expect(DisplayLine("short").displayRange(range) == nil)
    }

    @Test func aRangePastTheEndStopsThere() {
        #expect(DisplayLine("short").displayRange(LinkRange(location: 3, length: 40)) == 3..<5)
    }

    // MARK: Wrapping

    private static let metrics = CodeMetrics(fontSize: 10, width: 120)

    @Test(arguments: [
        "", "short", "    guard let tide = tides.first(where: { $0.time > now }) else { return nil }",
        String(repeating: "x", count: 95), String(repeating: " ", count: 60) + "deep", "a" + String(repeating: " ", count: 40) + "b",
        "\t\tlet name = \"\u{6F6E}\u{6C50}\u{6F6E}\u{6C50}\u{6F6E}\u{6C50}\u{6F6E}\u{6C50}\u{6F6E}\u{6C50}\u{6F6E}\u{6C50}\"",
        String(repeating: family, count: 12), String(repeating: "e\u{301}", count: 50),
    ])
    func aWrappedLineIsTheWholeLineInPartsThatFit(_ source: String) throws {
        let line = DisplayLine(source)
        let fragments = LineWrap.fragments(line, Self.metrics)
        #expect(fragments.first?.lowerBound == 0)
        #expect(fragments.last?.upperBound == line.utf16Count)
        for (one, next) in zip(fragments, fragments.dropFirst()) {
            #expect(one.upperBound == next.lowerBound)
            #expect(!one.isEmpty)
        }
        let text = line.text as NSString
        for fragment in fragments where fragment.lowerBound < text.length {
            // No character is cut in two.
            #expect(text.rangeOfComposedCharacterSequence(at: fragment.lowerBound).location == fragment.lowerBound)
            if line.isPlain {
                let columns = Self.metrics.columns - (fragment.lowerBound == 0 ? 0 : Self.metrics.hang(line))
                let part = text.substring(with: NSRange(fragment))
                // Space may hang past the end.
                #expect(part.count - part.reversed().prefix { $0 == " " }.count <= columns)
            }
        }
    }

    @Test func wrapsBetweenWords() {
        let line = DisplayLine("let station = stations.first")
        let parts = LineWrap.fragments(line, Self.metrics).map { (line.text as NSString).substring(with: NSRange($0)) }
        #expect(parts == ["let station = ", "stations.first"])
    }

    // MARK: Rows and selections

    private static func line(_ number: Int, _ text: String, _ kind: LinkLine.Kind = .context, isLast: Bool = false) -> LinkLine {
        LinkLine(
            kind: kind, oldNumber: kind == .added ? nil : number, newNumber: kind == .deleted ? nil : number, text: text, hasNoTrailingNewline: isLast
        )
    }

    private static let content = TextDiffContent(hunks: [
        LinkHunk(header: "@@ -1 +1 @@", lines: [line(1, "\tone \(wave)"), line(2, "two", .deleted), line(2, "", .added)]),
        LinkHunk(header: "@@ -9 +9 @@", lines: [line(9, "a line that's long enough to wrap", isLast: true)]),
    ], omittedLineCount: 3)

    @Test func rowsFillThePageInOrder() {
        let rows = DiffRows(Self.content, Self.metrics)
        #expect(rows.rows == [
            .hunk(0), .line(hunk: 0, line: 0), .line(hunk: 0, line: 1), .line(hunk: 0, line: 2),
            .hunk(1), .line(hunk: 1, line: 0), .noNewline(.context), .omitted(3),
        ])
        #expect(rows.tops.count == rows.rows.count + 1)
        #expect(rows.tops == rows.tops.sorted())
        for row in rows.rows.indices {
            #expect(rows.row(at: rows.tops[row]) == row)
            #expect(rows.row(at: rows.tops[row + 1] - 0.5) == row)
        }
        #expect(rows.row(at: -10) == 0)
        #expect(rows.row(at: rows.height + 10) == rows.rows.count - 1)
        let wrapped = rows.tops[6] - rows.tops[5]
        #expect(wrapped == Self.metrics.lineHeight * CGFloat(LineWrap.fragments(DisplayLine("a line that's long enough to wrap"), Self.metrics).count))
    }

    @Test func everyOffsetIsOnePlaceInTheText() throws {
        let text = DiffText(DiffRows(Self.content, Self.metrics))
        let drawn = "    one \(Self.wave)\ntwo\n\na line that's long enough to wrap"
        #expect(text.length == drawn.utf16.count)
        #expect(text.drawn(0..<text.length) == drawn)
        for offset in 0...text.length {
            let place = try #require(text.place(offset))
            #expect(text.offset(row: place.row, place.offset) == offset)
        }
    }

    @Test func copyingGivesTheCodeAsItIsInTheFile() {
        let text = DiffText(DiffRows(Self.content, Self.metrics))
        // Its tab, and none of the hunk's header between the lines.
        #expect(text.source(0..<text.length) == "\tone \(Self.wave)\ntwo\n\na line that's long enough to wrap")
        #expect(text.source(4..<7) == "one")
        #expect(text.source(8..<14) == "\(Self.wave)\ntwo")
        #expect(text.source(5..<5) == "")
    }

    // MARK: The page

    private let layout = ReaderLayout(headerHeight: 50, bodyHeights: [100, 1000, 30])

    @Test func cardsOnScreenAreFoundByWhereTheyAre() {
        #expect(layout.cards(from: 0, to: layout.height) == 0..<3)
        #expect(layout.cards(from: layout.tops[1] + 10, to: layout.tops[1] + 700) == 1..<2)
        #expect(layout.cards(from: layout.bottom(0), to: layout.tops[1]) == 1..<1)
        #expect(layout.cards(from: layout.height + 5, to: layout.height + 50).isEmpty)
        #expect(layout.card(at: -50) == 0)
        #expect(layout.card(at: layout.tops[1]) == 1)
        #expect(layout.card(at: layout.tops[1] - 1) == 0)
        #expect(ReaderLayout(headerHeight: 50, bodyHeights: []).card(at: 0) == nil)
    }

    @Test func aHeaderStaysOnScreenUntilItsCardLeaves() {
        #expect(layout.headerTop(1, screenTop: 0) == 0)
        #expect(layout.tops[1] + layout.headerTop(1, screenTop: layout.tops[1] + 400) == layout.tops[1] + 400)
        // Its card's foot pushes it off.
        let last = layout.headerTop(1, screenTop: layout.bottom(1))
        #expect(layout.tops[1] + last + layout.headerHeight <= layout.bottom(1))
        #expect(layout.headerTop(1, screenTop: layout.bottom(1) + 500) == last)
    }

    private static func numbered(_ lines: ClosedRange<Int>) -> TextDiffContent {
        TextDiffContent(hunks: [LinkHunk(header: "", lines: lines.map { line($0, "line \($0), which is long enough to wrap at some widths") })])
    }

    @Test(arguments: [
        NamedCase("at another text size", (Self.numbered(1...40), CodeMetrics(fontSize: 17, width: 200))),
        NamedCase("in a version with more above it", (Self.numbered(1...80), Self.metrics)),
        NamedCase("in a version that starts later", (Self.numbered(15...60), Self.metrics)),
    ])
    func theLineBeingReadStaysAtTheTop(_ example: NamedCase<(TextDiffContent, CodeMetrics)>) throws {
        let before = DiffRows(Self.numbered(10...50), Self.metrics)
        let row = try #require(before.row(ofNumber: 20, isOld: false))
        let place = ReadingPlace(file: FileID(rawValue: "a"), offset: before.tops[row] + 3, header: 50, rows: before)
        let after = DiffRows(example.value.0, example.value.1)
        let offset = place.offset(in: after, height: after.height)
        let new = try #require(after.row(at: offset).flatMap(after.line))
        #expect(new.newNumber == 20)
    }

    @Test func withoutItsDiffAPlaceStaysInsideTheFile() {
        let place = ReadingPlace(file: FileID(rawValue: "a"), offset: 900, header: 50, rows: nil)
        #expect(place.offset(in: nil, height: 200) == 200)
    }
}
