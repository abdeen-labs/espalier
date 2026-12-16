// What find matches in a diff's text.

import Foundation
import GitKit
import Testing
import TestSupport
@testable import EspalierUI

@Suite("Diff find")
struct DiffFindTests {
    /// A unified diff of one added line, `text`.
    private func document(adding text: String) -> DiffDocument {
        let lines = [
            DiffLine(text: "@@ -0,0 +1 @@", type: .hunk, originalLineNumber: nil, oldLineNumber: nil, newLineNumber: nil),
            DiffLine(text: "+" + text, type: .add, originalLineNumber: 1, oldLineNumber: nil, newLineNumber: 1),
        ]
        let hunk = DiffHunk(
            header: DiffHunkHeader(oldStartLine: 0, oldLineCount: 0, newStartLine: 1, newLineCount: 1),
            lines: lines,
            unifiedDiffStart: 0,
            unifiedDiffEnd: 1,
            expansionType: .none
        )
        return DiffDocument(input: DiffDocumentInput(hunks: [hunk], maxLineNumber: 1, isSplit: false))
    }

    @Test("finds text whatever its case and however its accents are written", arguments: [
        NamedCase("another case", (text: "let Value = 1", query: "VALUE", range: 4..<9)),
        NamedCase("an accent as its own code point, for a query with one", (text: "cafe\u{301} au lait", query: "caf\u{E9}", range: 0..<5)),
        NamedCase("an accent in one code point, for a query with two", (text: "caf\u{E9} au lait", query: "cafe\u{301}", range: 0..<4)),
        NamedCase("an accented capital, for a small letter", (text: "\u{C9}t\u{E9}", query: "\u{E9}t\u{E9}", range: 0..<3)),
    ])
    func finds(_ testCase: NamedCase<(text: String, query: String, range: Range<Int>)>) {
        let found = DiffFindText(document(adding: testCase.value.text)).matches(of: testCase.value.query, limit: 10)
        #expect(found.matches.map(\.range) == [testCase.value.range])
    }
}
