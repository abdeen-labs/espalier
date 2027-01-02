// The menu bar item's image, larger than it shows, and its card: work changing
// and work that needs the user, with an iPhone paired; more than fits; and
// with nothing changing.

import EspalierLink
@testable import EspalierCore
import EspalierCoreTestSupport
import GitKit
import SwiftUI
import Testing
@testable import EspalierUI

@Suite("Menu bar", .captures) @MainActor
struct MenuBarCaptures {
    private let area = "Menu Bar"

    private func card(_ board: HomeCaptureBoard, phones: [PairedPhone] = [], named name: String) {
        let home = board.content()
        let format = NumberFormat(thousandsSeparator: .comma, decimalSeparator: .period)
        var counts: [WorktreeKey: WorkLineCounts] = [:]
        for (index, key) in MenuBarContent(home, numberFormat: format).changing.enumerated() {
            counts[key] = WorkLineCounts(added: 412 / (index + 1), deleted: 86 / (index * 3 + 1))
        }
        let shape = RoundedRectangle(cornerRadius: Metrics.Radius.sheet, style: .continuous)
        capture(
            MenuBarCard(content: MenuBarContent(home, counts: counts, phones: phones, numberFormat: format))
                .surface(Color(espalier: Palette.background), elevation: .floating, in: shape)
                .padding(30),
            named: name,
            area: area
        )
    }

    @Test("the card")
    func cards() {
        let phone = PairedPhone(id: ChannelID(), name: "iPhone 18 Pro", pairedAt: .now, status: .connected)
        card(HomeCaptureBoard.full(), phones: [phone], named: "card")
        card(HomeCaptureBoard.full(needsYou: false, inProgress: false), named: "card-quiet")
        var long = HomeCaptureBoard()
        for index in 1...7 {
            long.add("a-repository-with-a-long-name-\(index)", branch: "feature/a-branch-with-a-long-name-too", changed: 3, minutesAgo: 1)
        }
        card(long, named: "card-long")
    }

    @Test("the image, at its size and larger")
    func image() {
        capture(
            HStack(spacing: 20) {
                Image(nsImage: BrandMark.menuBarImage())
                Image(nsImage: BrandMark.menuBarImage(size: 120))
            }
            .foregroundStyle(.primary)
            .padding(20),
            named: "image",
            area: area
        )
    }
}
