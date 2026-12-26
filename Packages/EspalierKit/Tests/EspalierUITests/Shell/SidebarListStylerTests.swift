// The sidebar list's styler turns off the highlight of the table in its own
// column, and never of one in another column of the split view, which draws
// its selection with it (a pull request's files).

import AppKit
import Testing
@testable import EspalierUI

@Suite("Sidebar list styler") @MainActor
struct SidebarListStylerTests {
    /// A split view with the styler in its first column, beside `sidebar`
    /// when there is one, and `detail` in its second.
    private func makeSplitView(sidebar: NSTableView?, detail: NSTableView) -> (NSSplitView, SidebarListStyler.StylerView) {
        let styler = SidebarListStyler.StylerView()
        let splitView = NSSplitView(frame: NSRect(x: 0, y: 0, width: 600, height: 400))
        let columns = [NSView(), NSView()]
        for column in columns {
            splitView.addArrangedSubview(column)
        }
        columns[1].addSubview(detail)
        if let sidebar {
            columns[0].addSubview(sidebar)
        }
        columns[0].addSubview(styler)
        return (splitView, styler)
    }

    @Test("without a table in its column, another column's keeps its highlight")
    func withoutTable() {
        let detail = NSTableView()
        let style = detail.selectionHighlightStyle
        let (splitView, styler) = makeSplitView(sidebar: nil, detail: detail)

        #expect(!styler.apply())
        #expect(detail.selectionHighlightStyle == style)
        withExtendedLifetime(splitView) {}
    }

    @Test("its column's table loses its highlight, and another column's keeps it")
    func withTable() {
        let sidebar = NSTableView()
        let detail = NSTableView()
        let style = detail.selectionHighlightStyle
        let (splitView, styler) = makeSplitView(sidebar: sidebar, detail: detail)

        #expect(styler.apply())
        #expect(sidebar.selectionHighlightStyle == .none)
        #expect(detail.selectionHighlightStyle == style)
        withExtendedLifetime(splitView) {}
    }
}
