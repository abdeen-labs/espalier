// Settings ▸ iPhone (without a relay in the build, with nothing paired, and
// with iPhones paired: connected, away, never connected, and with the relay
// out of reach), and the pairing sheet in each of its states, on fixed
// values.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierLink
import Foundation
import SwiftUI
import Testing
import TestSupport
@testable import EspalierUI

@Suite("iPhone", .captures, .offline) @MainActor
struct PhoneCaptures {
    private let area = "iPhone"
    private let now = Date(timeIntervalSince1970: 1_700_000_000)

    private func pane(_ phones: [PairedPhone], isAvailable: Bool = true, named name: String) throws {
        let harness = try AppHarness()
        let app = harness.makeApp()
        let form = PhoneForm(preferences: app.preferences, phones: phones, isAvailable: isAvailable, now: now)
        capture(
            SettingsLayout(selection: .constant(.phone)) { form }.frame(width: Metrics.SettingsCards.windowWidth),
            named: name,
            area: area
        )
    }

    private func phone(_ name: String, _ status: PairedPhone.Status) -> PairedPhone {
        PairedPhone(id: ChannelID(), name: name, pairedAt: now, status: status)
    }

    @Test("the pane")
    func panes() throws {
        try pane([], isAvailable: false, named: "pane-unavailable")
        try pane([], named: "pane-none")
        try pane([phone("iPhone", .connected)], named: "pane-connected")
        try pane([
            phone("iPhone 17 Pro", .away(lastSeen: now.addingTimeInterval(-42 * 60))),
            phone("Old iPhone", .away(lastSeen: nil)),
            phone("Work iPhone", .macOffline),
        ], named: "pane-several")
    }

    @Test("the pairing sheet")
    func sheet() throws {
        let relay = try #require(URL(string: "https://relay.example.com"))
        let invitation = PairingInvitation(relay: relay, macName: "MacBook Pro", now: now)
        let states: [(String, PhonePairingState)] = [
            ("preparing", .preparing),
            ("unreachable", .unreachable),
            ("code", .showingCode(invitation.code.url, expires: invitation.expires)),
            ("finishing", .finishing),
            ("paired", .paired(name: "iPhone 17 Pro")),
            ("expired", .expired),
            ("failed", .failed),
        ]
        for (name, state) in states {
            capture(PairPhoneContent(state: state), named: "sheet-\(name)", area: area)
        }
    }
}
