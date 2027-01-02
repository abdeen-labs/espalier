// Espalier's menu bar item (Settings ▸ Advanced): the peach, and a card under
// it with the work that's changing and what needs the user. It's the menu bar
// app's (`MenuBarAppDelegate`).

import AppKit
import Observation
import SwiftUI

/// The menu bar item.
@MainActor @Observable
final class MenuBarItem {
    /// What the card shows.
    var content: MenuBarContent
    @ObservationIgnored private let willOpen: () -> Void
    @ObservationIgnored private let didOpen: (Bool) -> Void
    @ObservationIgnored private let perform: (MenuBarAction) -> Void
    @ObservationIgnored private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    @ObservationIgnored private var popover: PopoverController?
    /// Closes the card on a click in another app.
    @ObservationIgnored private var clickMonitor: Any?
    /// How many clicks there had been when one closed the card.
    @ObservationIgnored private var clicksAtClose: UInt32?

    var isCardOpen: Bool {
        popover != nil
    }

    /// - Parameters:
    ///   - willOpen: Called before the card opens.
    ///   - didOpen: Called with whether the card is open, each time that
    ///     changes.
    ///   - perform: Does what was clicked in the card.
    init(
        content: MenuBarContent,
        willOpen: @escaping () -> Void,
        didOpen: @escaping (Bool) -> Void,
        perform: @escaping (MenuBarAction) -> Void
    ) {
        self.content = content
        self.willOpen = willOpen
        self.didOpen = didOpen
        self.perform = perform
        item.button?.image = BrandMark.menuBarImage()
        item.button?.toolTip = "Espalier"
        item.button?.target = self
        item.button?.action = #selector(toggle)
        item.button?.sendAction(on: [.leftMouseDown, .rightMouseDown])
    }

    @objc private func toggle() {
        if let popover {
            popover.close()
            return
        }
        // A click on the item while the card is open can close it as a click
        // outside before it gets here. That click doesn't open it again.
        let isClosingClick = clicksAtClose == Self.clickCount()
        clicksAtClose = nil
        guard !isClosingClick, let button = item.button else {
            return
        }
        willOpen()
        let popover = PopoverController(title: "Espalier") { [weak self] in
            if let self {
                MenuBarMenu(item: self) { [weak self] action in
                    self?.popover?.close(animated: false)
                    self?.perform(action)
                }
            }
        }
        popover.onClose = { [weak self] reason in
            self?.didClose(reason)
        }
        // It shows over whatever app is active, and this one never is.
        popover.panel.canHide = false
        popover.panel.collectionBehavior.insert(.canJoinAllSpaces)
        popover.panel.collectionBehavior.remove(.transient)
        self.popover = popover
        popover.show(relativeTo: button.bounds, of: button)
        guard popover.isOpen else {
            self.popover = nil
            return
        }
        // The app's appearance: the menu bar's follows the wallpaper.
        popover.panel.appearance = nil
        // Escape closes it.
        popover.panel.makeKey()
        button.highlight(true)
        didOpen(true)
        clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.popover?.panel.close(reason: .outsideClick)
            }
        }
    }

    private func didClose(_ reason: AnchoredPanel.CloseReason) {
        if reason == .outsideClick || reason == .appDeactivated {
            clicksAtClose = Self.clickCount()
        }
        popover = nil
        item.button?.highlight(false)
        if let clickMonitor {
            NSEvent.removeMonitor(clickMonitor)
        }
        clickMonitor = nil
        didOpen(false)
    }

    /// How many times a mouse button has gone down, in any app.
    private static func clickCount() -> UInt32 {
        [CGEventType.leftMouseDown, .rightMouseDown, .otherMouseDown].reduce(0) { count, type in
            count &+ CGEventSource.counterForEventType(.combinedSessionState, eventType: type)
        }
    }
}
