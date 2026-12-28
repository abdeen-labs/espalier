// Where the reader's files are on its page: cards down it, each a header
// over its body. Every height is known, so finding what's on screen is a
// search, however long the page is. The header of the file at the top of
// the screen stays there until its card's foot pushes it off.

import CoreGraphics

nonisolated struct ReaderLayout: Equatable, Sendable {
    /// Between the cards.
    static let spacing: CGFloat = 10
    /// Above the first card.
    static let topPadding: CGFloat = 6
    /// Below a body, inside its card.
    static let footPadding: CGFloat = 8
    static let radius: CGFloat = 24

    let headerHeight: CGFloat
    let bodyHeights: [CGFloat]
    /// Where each card starts.
    let tops: [CGFloat]
    let height: CGFloat

    init(headerHeight: CGFloat, bodyHeights: [CGFloat]) {
        self.headerHeight = headerHeight
        self.bodyHeights = bodyHeights
        var top = Self.topPadding
        tops = bodyHeights.map { body in
            defer { top += headerHeight + body + Self.footPadding + Self.spacing }
            return top
        }
        height = bodyHeights.isEmpty ? 0 : top - Self.spacing
    }

    func cardHeight(_ index: Int) -> CGFloat {
        headerHeight + bodyHeights[index] + Self.footPadding
    }

    func bottom(_ index: Int) -> CGFloat {
        tops[index] + cardHeight(index)
    }

    /// The cards that reach into a part of the page.
    func cards(from minY: CGFloat, to maxY: CGFloat) -> Range<Int> {
        let start = partition { bottom($0) > minY }
        return start..<max(start, partition { tops[$0] >= maxY })
    }

    /// The card read when the top of the screen is at `y`: the last one that
    /// starts there or above.
    func card(at y: CGFloat) -> Int? {
        tops.isEmpty ? nil : max(0, partition { tops[$0] > y + 0.5 } - 1)
    }

    /// Where a card's header is, from the card's top.
    func headerTop(_ index: Int, screenTop: CGFloat) -> CGFloat {
        let last = max(0, cardHeight(index) - headerHeight - Self.radius)
        return min(max(0, screenTop - tops[index]), last)
    }

    /// The first index for which `isPast`, which stays true once it is.
    private func partition(_ isPast: (Int) -> Bool) -> Int {
        var low = 0
        var high = tops.count
        while low < high {
            let middle = (low + high) / 2
            if isPast(middle) {
                high = middle
            } else {
                low = middle + 1
            }
        }
        return low
    }
}
