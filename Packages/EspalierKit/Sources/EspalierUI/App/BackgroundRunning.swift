// Espalier running without a window: what keeps it running, whether it has
// its Dock icon, and what opened it or asked it to quit.

import AppKit
import EspalierCore

/// What keeps Espalier running without a window.
@MainActor
enum BackgroundRunning {
    /// Whether closing the main window leaves Espalier running: Settings
    /// says it keeps running, or an iPhone is paired.
    static func staysOpen(_ app: AppModel) -> Bool {
        app.preferences.keepsRunningAfterQuit || app.phone.isPaired
    }
}

/// Espalier's Dock icon: shown, but for while Espalier has its menu bar item
/// and no window.
@MainActor
enum DockPresence {
    /// Shows the icon, before a window opens.
    static func showIcon() {
        set(.regular)
    }

    static func update(hasMenuBarItem: Bool, hasWindow: Bool) {
        set(hasMenuBarItem && !hasWindow ? .accessory : .regular)
    }

    private static func set(_ policy: NSApplication.ActivationPolicy) {
        guard let app = NSApp, app.activationPolicy() != policy, app.activationPolicy() != .prohibited else {
            return
        }
        app.setActivationPolicy(policy)
    }
}

/// The windows macOS reopens at launch, after a restart or while its
/// "Close windows when quitting an application" setting is off.
@MainActor
enum WindowRestoration {
    /// Keeps macOS from reopening any at this launch. Call before launch
    /// finishes. Windows still open at their last size and position.
    static func skip() {
        UserDefaults.standard.register(defaults: ["ApplePersistenceIgnoreState": true])
    }
}

/// What an Apple event that opened Espalier, or asked it to quit, says of
/// who sent it.
nonisolated enum AppEventSource {
    private static let loginWindow = "com.apple.loginwindow"
    private static let dock = "com.apple.dock"

    /// Whether logging in opened Espalier: as a login item, or while it
    /// opens at login (`opensAtLogin`), as an app that was open at logout.
    /// With the setting off, macOS reopens it with its window.
    static func isLogin(_ event: NSAppleEventDescriptor?, opensAtLogin: Bool) -> Bool {
        guard let event else {
            return false
        }
        if event.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue == OSType(keyAELaunchedAsLogInItem) {
            return true
        }
        return opensAtLogin && sender(of: event) == loginWindow
    }

    /// Whether the Dock asks Espalier to quit: Quit in its icon's menu, or
    /// Command-Q in the app switcher.
    static func isDock(_ event: NSAppleEventDescriptor?) -> Bool {
        event.map { sender(of: $0) == dock } ?? false
    }

    private static func sender(of event: NSAppleEventDescriptor) -> String? {
        guard let process = event.attributeDescriptor(forKeyword: AEKeyword(keySenderPIDAttr))?.int32Value, process > 0 else {
            return nil
        }
        return NSRunningApplication(processIdentifier: process)?.bundleIdentifier
    }
}
