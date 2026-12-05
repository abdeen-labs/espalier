// Text that reads right to left in the diff: which characters do (the
// bidirectional levels), the runs a line's layout makes of them, and a
// click in one.

import AppKit
import EspalierCore
import GitKit
import Testing
import TestSupport
@testable import EspalierUI

@Suite("Right-to-left text in the diff", .hangGuard(minutes: 5)) @MainActor
struct DiffRightToLeftTests {
    /// The levels of `text`'s scalars, one digit each; nil when nothing
    /// reads right to left.
    private func levels(_ text: String) -> String? {
        BidiLevels.resolve(Array(text.unicodeScalars))?.map(String.init).joined()
    }

    @Test("resolves levels", arguments: [
        NamedCase("left-to-right text has none", (text: "let x = 12 // caf\u{00E9}", expected: String?.none)),
        NamedCase("a Hebrew word between Latin words", (text: "ab \u{05D0}\u{05D1} cd", expected: "00011000")),
        NamedCase("the space between two Arabic words reads with them", (text: "\u{0628}\u{0627} \u{0628}\u{0627}", expected: "11111")),
        NamedCase("a number after Arabic is part of its run", (text: "\u{0628}\u{0627} 12 x", expected: "1112200")),
        NamedCase("a number after Hebrew is part of its run", (text: "\u{05D0} 12", expected: "1122")),
        NamedCase("a number after Latin stays left to right", (text: "a 12 \u{05D0}", expected: "000001")),
        NamedCase("an Arabic-Indic number", (text: "\u{0628} \u{0661}\u{0662}", expected: "1122")),
        NamedCase("the quotes around Arabic stay left to right", (text: "'\u{0628}\u{0627}'", expected: "0110")),
        NamedCase("punctuation between Arabic words reads with them", (text: "\u{0628}\"; // \u{0627}", expected: "11111111")),
        NamedCase("brackets inside right-to-left text read with it", (text: "\u{05D0} (\u{05D1}) \u{05D2}", expected: "1111111")),
        NamedCase("brackets after Latin stay left to right around Hebrew", (text: "f(\u{05D0}) \u{05D1}", expected: "001001")),
        NamedCase("a mark takes its letter's level", (text: "\u{05D0}\u{05B8}a", expected: "110")),
        NamedCase("a tab and the space before it stay left to right", (text: "\u{05D0} \t\u{05D1}", expected: "1001")),
    ] as [NamedCase<(text: String, expected: String?)>])
    func resolvesLevels(_ testCase: NamedCase<(text: String, expected: String?)>) {
        #expect(levels(testCase.value.text) == testCase.value.expected)
    }

    /// The runs of `text`'s visual lines at `columnsPerLine`.
    private func runs(_ text: String, columnsPerLine: Int = .max) -> [[LineLayout.Run]] {
        let info = LineTextInfo(text, skippingFirstScalar: false, tabSize: 4)
        let layout = LineLayout(text, skippingFirstScalar: false, info: info, tabSize: 4, columnsPerLine: columnsPerLine)
        return (0..<layout.visualLineCount).map { layout.runs(ofVisualLine: $0, units: Array(text.utf16)) }
    }

    @Test("a right-to-left run between code takes the columns its characters count")
    func runBetweenCode() {
        #expect(runs("x = '\u{05D0}\u{05D1} \u{05D2}';") == [[
            LineLayout.Run(range: 0..<5, column: 0, isSimple: true),
            LineLayout.Run(range: 5..<9, column: 5, isSimple: false, isRightToLeft: true, columns: 4),
            LineLayout.Run(range: 9..<11, column: 9, isSimple: true),
        ]])
    }

    @Test("a right-to-left run before a line's trailing spaces ends the line, and leaves them out")
    func runEndingLine() {
        #expect(runs("// \u{0628}\u{064E}\u{0627}  ") == [[
            LineLayout.Run(range: 0..<3, column: 0, isSimple: true),
            LineLayout.Run(range: 3..<6, column: 3, isSimple: false, isRightToLeft: true, columns: 2, endsLine: true),
            LineLayout.Run(range: 6..<8, column: 5, isSimple: true),
        ]])
    }

    @Test("a right-to-left run that wraps is a run on each visual line")
    func runWrapping() {
        #expect(runs("ab \u{05D0}\u{05D1}\u{05D2}\u{05D3}\u{05D4}", columnsPerLine: 6) == [
            [
                LineLayout.Run(range: 0..<3, column: 0, isSimple: true),
                LineLayout.Run(range: 3..<6, column: 3, isSimple: false, isRightToLeft: true, columns: 3, endsLine: true),
            ],
            [
                LineLayout.Run(range: 6..<8, column: 2, isSimple: false, isRightToLeft: true, columns: 2, endsLine: true),
            ],
        ])
    }

    @Test("a click in a right-to-left run finds its end at its left and its start at its right")
    func clickInRun() async throws {
        let word = "\u{05D0}\u{05D1}\u{05D2}\u{05D3}\u{05D4}\u{05D5}"
        let raw = try DiffParser().parse("""
        diff --git a/a.txt b/a.txt
        new file mode 100644
        index 0000000..1111111
        --- /dev/null
        +++ b/a.txt
        @@ -0,0 +1,1 @@
        +ab \(word)
        """)
        let diff = TextDiff(text: raw.contents, hunks: raw.hunks, lineEndingsChange: nil, maxLineNumber: raw.maxLineNumber, hasHiddenBidiChars: raw.hasHiddenBidiChars)
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 600, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        let controller = DiffTableController()
        window.contentView = controller.scrollView
        controller.scrollView.layoutSubtreeIfNeeded()
        controller.apply(DiffTableContent(fileID: "a", diff: diff))
        await controller.documentIdle()
        defer {
            controller.tearDown()
            window.contentView = nil
        }

        // Across the run's columns, a point at a time.
        let y = controller.tableView.rect(ofRow: 1).midY
        let start = controller.geometry.x(ofColumn: 3, side: .before, scrollX: 0)
        let end = controller.geometry.x(ofColumn: 9, side: .before, scrollX: 0)
        let offsets: [Int] = stride(from: start + 0.5, to: end, by: 1).compactMap { x in
            if case .text(_, _, let offset) = controller.hit(at: CGPoint(x: x, y: y)) {
                return offset
            }
            return nil
        }
        #expect(offsets.first == 9)
        #expect(offsets.contains(3))
        #expect(offsets == offsets.sorted(by: >))
        #expect(Set(offsets) == Set(3...9))
    }
}
