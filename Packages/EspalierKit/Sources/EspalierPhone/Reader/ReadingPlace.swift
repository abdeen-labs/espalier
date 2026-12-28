// Where the reader is, in terms that outlast a change of layout: the file at
// the top and the line there, so what's read stays put as diffs load above
// it, files come and go, and a file's new version takes its place.

import CoreGraphics
import EspalierLink
import Foundation

nonisolated struct ReadingPlace: Equatable, Sendable {
    /// A line by its number in the new file, or in the old one.
    struct Line: Equatable, Sendable {
        var number: Int
        var isOld: Bool
    }

    var file: FileID
    /// The distance from the top of the file's card to the top of the
    /// screen.
    var offset: CGFloat
    /// The line at the top of the screen, and how far past its top that is.
    var line: Line?
    var lineOffset: CGFloat = 0

    /// The place `offset` into a file whose code starts `header` below its
    /// top.
    init(file: FileID, offset: CGFloat, header: CGFloat, rows: DiffRows?) {
        self.file = file
        self.offset = offset
        // The header stays at the top of the screen, over the code.
        guard let rows, offset > 0, let first = rows.row(at: offset), let row = (first..<rows.rows.count).first(where: { rows.line($0) != nil }),
              let line = rows.line(row)
        else {
            return
        }
        if let number = line.newNumber {
            self.line = Line(number: number, isOld: false)
        } else if let number = line.oldNumber {
            self.line = Line(number: number, isOld: true)
        }
        lineOffset = offset - rows.tops[row]
    }

    /// How far into the file the same place is, laid out as it is now.
    func offset(in rows: DiffRows?, height: CGFloat) -> CGFloat {
        if offset > 0, let line, let rows, let row = rows.row(ofNumber: line.number, isOld: line.isOld) {
            return max(0, rows.tops[row] + lineOffset)
        }
        return min(offset, max(height, 0))
    }
}
