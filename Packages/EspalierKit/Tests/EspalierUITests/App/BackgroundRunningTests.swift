// Running without a window: what opened Espalier, and its login item.

import AppKit
@testable import EspalierCore
import EspalierCoreTestSupport
import Testing
@testable import EspalierUI

@Suite("Running in the background") @MainActor
struct BackgroundRunningTests {
    private func openEvent(_ property: OSType?) -> NSAppleEventDescriptor {
        let event = NSAppleEventDescriptor(
            eventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(kAEOpenApplication),
            targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID),
            transactionID: AETransactionID(kAnyTransactionID)
        )
        if let property {
            event.setParam(NSAppleEventDescriptor(enumCode: property), forKeyword: AEKeyword(keyAEPropData))
        }
        return event
    }

    @Test("tells a login item's launch from any other", arguments: [true, false])
    func login(opensAtLogin: Bool) {
        func isLogin(_ event: NSAppleEventDescriptor?) -> Bool {
            AppEventSource.isLogin(event, opensAtLogin: opensAtLogin)
        }
        #expect(isLogin(openEvent(OSType(keyAELaunchedAsLogInItem))))
        #expect(!isLogin(openEvent(OSType(keyAELaunchedAsServiceItem))))
        #expect(!isLogin(openEvent(nil)))
        #expect(!isLogin(nil))
    }

    @Test("Espalier stays open without its window only while the setting is on")
    func staysOpen() throws {
        let app = try AppHarness().makeApp()
        #expect(!BackgroundRunning.staysOpen(app))
        app.preferences.showsMenuBarItem = true
        #expect(!BackgroundRunning.staysOpen(app))
        app.preferences.keepsRunningAfterQuit = true
        #expect(BackgroundRunning.staysOpen(app))
    }

    private struct Refused: Error {}

    /// macOS's side of the login item.
    private final class System {
        var status = LoginItem.Status.off
        var refuses = true
    }

    @Test("a login item turned off in System Settings waits for approval, and a failure leaves it off")
    func loginItem() {
        let system = System()
        let item = LoginItem(service: LoginItem.Service(status: { system.status }, set: { isOn in
            if system.refuses {
                throw Refused()
            }
            system.status = isOn ? .on : .off
        }))
        item.isOn = true
        #expect(!item.isOn)
        #expect(item.hasFailed)

        // Registering throws, but macOS keeps the request.
        system.status = .needsApproval
        item.isOn = true
        #expect(item.status == .needsApproval)
        #expect(!item.hasFailed)

        system.refuses = false
        item.isOn = true
        #expect(item.status == .on)
        item.isOn = false
        #expect(item.status == .off)
    }
}
