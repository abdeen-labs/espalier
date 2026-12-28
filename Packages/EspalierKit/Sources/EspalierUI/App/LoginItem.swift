// Opening Espalier at login: macOS keeps the setting, in System Settings ▸
// General ▸ Login Items.

import AppKit
import EspalierSupport
import Observation
import ServiceManagement
import os

private let logger = Log.logger(category: "login-item")

/// Whether Espalier opens at login.
@MainActor @Observable
final class LoginItem {
    static let shared = LoginItem()

    enum Status: Sendable, Equatable {
        case off, on
        /// Turned on here, and off in System Settings.
        case needsApproval
    }

    private(set) var status: Status
    /// Whether the last change failed.
    private(set) var hasFailed = false
    @ObservationIgnored private let service: Service

    /// macOS's login item, or a test's.
    struct Service {
        var status: @MainActor () -> Status
        var set: @MainActor (Bool) throws -> Void

        static let app = Service(
            status: {
                switch SMAppService.mainApp.status {
                case .enabled: .on
                case .requiresApproval: .needsApproval
                default: .off
                }
            },
            set: { isOn in
                if isOn {
                    try SMAppService.mainApp.register()
                } else {
                    try SMAppService.mainApp.unregister()
                }
            }
        )
    }

    init(service: Service = .app) {
        self.service = service
        status = service.status()
    }

    var isOn: Bool {
        get { status != .off }
        set {
            do {
                try service.set(newValue)
                hasFailed = false
            } catch {
                logger.error("Could not change the login item: \(error.localizedDescription, privacy: .public)")
                hasFailed = true
            }
            refresh()
            // Registering an item the user turned off in System Settings
            // throws, and leaves it waiting for them there.
            if status == .needsApproval {
                hasFailed = false
            }
        }
    }

    /// Reads the status again: it changes in System Settings too.
    func refresh() {
        let now = service.status()
        if now != status {
            status = now
        }
    }

    func openSystemSettings() {
        SMAppService.openSystemSettingsLoginItems()
    }
}
