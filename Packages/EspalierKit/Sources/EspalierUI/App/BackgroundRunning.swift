// Opening Espalier without a window, at login, and what opened it or asks it
// to quit.

import AppKit
import EspalierCore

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

/// What an Apple event that opened Espalier, or asks it to quit, says of why.
nonisolated enum AppEventSource {
    private static let loginWindow = "com.apple.loginwindow"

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

    /// Whether it asks Espalier to quit because the user is logging out,
    /// restarting, or shutting down.
    static func isLogout(_ event: NSAppleEventDescriptor?) -> Bool {
        event?.attributeDescriptor(forKeyword: AEKeyword(kAEQuitReason)) != nil
    }

    private static func sender(of event: NSAppleEventDescriptor) -> String? {
        guard let process = event.attributeDescriptor(forKeyword: AEKeyword(keySenderPIDAttr))?.int32Value, process > 0 else {
            return nil
        }
        return NSRunningApplication(processIdentifier: process)?.bundleIdentifier
    }
}
