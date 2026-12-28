// Espalier's menu bar item (Settings ▸ Advanced): the peach, and a card under
// it with the work that's changing and what needs the user.

import AppKit
import EspalierCore
import SwiftUI

/// The menu bar item, there while the setting is on.
@MainActor
final class MenuBarItem {
    private let app: AppModel
    private weak var delegate: EspalierAppDelegate?
    private let model: MenuBarModel
    private var item: NSStatusItem?
    private var popover: PopoverController?
    /// Closes the card on a click in another app.
    private var clickMonitor: Any?

    init(app: AppModel, delegate: EspalierAppDelegate) {
        self.app = app
        self.delegate = delegate
        model = MenuBarModel(app: app)
        update()
    }

    /// Adds or removes the item as the setting changes.
    private func update() {
        let isShown = withObservationTracking {
            app.preferences.showsMenuBarItem
        } onChange: { [weak self] in
            Task { @MainActor in
                self?.update()
            }
        }
        if isShown, item == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
            item.button?.image = BrandMark.menuBarImage()
            item.button?.toolTip = "Espalier"
            item.button?.target = self
            item.button?.action = #selector(toggle)
            item.button?.sendAction(on: [.leftMouseDown, .rightMouseDown])
            self.item = item
        } else if !isShown, let item {
            popover?.close(animated: false)
            NSStatusBar.system.removeStatusItem(item)
            self.item = nil
        }
        delegate?.updateBackground()
    }

    @objc private func toggle() {
        if let popover {
            popover.close()
            return
        }
        guard let button = item?.button else {
            return
        }
        let popover = PopoverController(title: "Espalier") { [app, model, weak self] in
            MenuBarMenu(app: app, model: model) { action in
                self?.run(action)
            }
        }
        popover.onClose = { [weak self] _ in
            self?.didClose()
        }
        // It shows over whatever app is active, with Espalier hidden or not.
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
        clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.popover?.close()
            }
        }
    }

    private func didClose() {
        popover = nil
        item?.button?.highlight(false)
        if let clickMonitor {
            NSEvent.removeMonitor(clickMonitor)
        }
        clickMonitor = nil
    }

    private func run(_ action: MenuBarAction) {
        popover?.close(animated: false)
        switch action {
        case .open(let key):
            delegate?.showMainWindow { $0.actions.perform(.openWork(key, place: nil)) }
        case .showHome:
            delegate?.showMainWindow { $0.actions.perform(.showHome) }
        case .openEspalier:
            delegate?.showMainWindow()
        case .quit:
            AppTermination.quit()
        }
    }
}
