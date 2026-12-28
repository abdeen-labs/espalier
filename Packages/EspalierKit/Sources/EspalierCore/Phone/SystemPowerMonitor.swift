import EspalierSupport
import Foundation
import IOKit
import IOKit.pwr_mgt
import os

private let logger = Log.logger(category: "phone")

/// Tells of the Mac going to sleep, holding it up until the work before
/// sleep is done, and of it waking.
@MainActor
public protocol PowerMonitor: AnyObject, Sendable {
    func start(willSleep: @escaping @MainActor () async -> Void, didWake: @escaping @MainActor () -> Void)
    func stop()
}

/// The system's power notifications. `NSWorkspace.willSleepNotification`
/// lets the Mac sleep once its observers return, before anything
/// asynchronous they started is done; these are answered when the work is
/// (macOS waits up to 30 seconds for the answer).
@MainActor
public final class SystemPowerMonitor: PowerMonitor {
    // `kIOMessage…` are macros Swift doesn't import.
    private static let canSystemSleep: UInt32 = 0xE000_0270
    private static let systemWillSleep: UInt32 = 0xE000_0280
    private static let systemHasPoweredOn: UInt32 = 0xE000_0300

    private var rootPort: io_connect_t = 0
    private var notificationPort: IONotificationPortRef?
    private var notifier: io_object_t = 0
    private var willSleep: (@MainActor () async -> Void)?
    private var didWake: (@MainActor () -> Void)?

    public init() {}

    isolated deinit {
        stop()
    }

    public func start(willSleep: @escaping @MainActor () async -> Void, didWake: @escaping @MainActor () -> Void) {
        self.willSleep = willSleep
        self.didWake = didWake
        guard rootPort == 0 else {
            return
        }
        // The callback runs on the main queue, and `stop()` ends it before
        // this object goes.
        let context = Unmanaged.passUnretained(self).toOpaque()
        rootPort = IORegisterForSystemPower(context, &notificationPort, { context, _, message, argument in
            guard let context else {
                return
            }
            let notification = Int(bitPattern: argument)
            let monitor = Unmanaged<SystemPowerMonitor>.fromOpaque(context)
            MainActor.assumeIsolated {
                monitor.takeUnretainedValue().receive(message, notification)
            }
        }, &notifier)
        guard rootPort != 0, let notificationPort else {
            logger.error("Could not register for the system's power notifications")
            return
        }
        IONotificationPortSetDispatchQueue(notificationPort, .main)
    }

    public func stop() {
        willSleep = nil
        didWake = nil
        guard rootPort != 0 else {
            return
        }
        IODeregisterForSystemPower(&notifier)
        IOServiceClose(rootPort)
        if let notificationPort {
            IONotificationPortDestroy(notificationPort)
        }
        rootPort = 0
        notifier = 0
        notificationPort = nil
    }

    private func receive(_ message: UInt32, _ notification: Int) {
        let port = rootPort
        switch message {
        case Self.canSystemSleep:
            IOAllowPowerChange(port, notification)
        case Self.systemWillSleep:
            Task {
                await willSleep?()
                IOAllowPowerChange(port, notification)
            }
        case Self.systemHasPoweredOn:
            didWake?()
        default:
            break
        }
    }
}
