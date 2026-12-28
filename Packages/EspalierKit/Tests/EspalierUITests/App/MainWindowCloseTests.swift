// Closing the main window: it quits Espalier, or hides the window while
// Espalier keeps running without it. The window's own delegate is
// asked first either way.

import AppKit
import Testing
@testable import EspalierUI

@Suite("Closing the main window") @MainActor
struct MainWindowCloseTests {
    private final class Refusing: NSObject, NSWindowDelegate {
        func windowShouldClose(_ sender: NSWindow) -> Bool {
            false
        }
    }

    private func close(staysOpen: Bool, original: (any NSWindowDelegate)? = nil) -> (closes: Bool, quits: Int, hides: Int, isVisible: Bool) {
        let window = NSWindow(contentRect: NSRect(x: -10_000, y: -10_000, width: 100, height: 100), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderBack(nil)
        defer { window.orderOut(nil) }
        let proxy = MainWindowDelegateProxy()
        proxy.original = original
        proxy.staysOpen = { staysOpen }
        var quits = 0
        proxy.quit = { quits += 1 }
        var hides = 0
        proxy.didHide = { hides += 1 }
        let closes = proxy.windowShouldClose(window)
        return (closes, quits, hides, window.isVisible)
    }

    @Test("it quits, and the window stays for the quit guard to ask on")
    func quits() {
        let result = close(staysOpen: false)
        #expect(!result.closes)
        #expect(result.quits == 1)
        #expect(result.hides == 0)
        #expect(result.isVisible)
    }

    @Test("while Espalier keeps running it hides the window and doesn't quit")
    func hides() {
        let result = close(staysOpen: true)
        #expect(!result.closes)
        #expect(result.quits == 0)
        #expect(result.hides == 1)
        #expect(!result.isVisible)
    }

    @Test("a window whose own delegate keeps it open does neither", arguments: [true, false])
    func refused(staysOpen: Bool) {
        let refusing = Refusing()
        let result = close(staysOpen: staysOpen, original: refusing)
        #expect(!result.closes)
        #expect(result.quits == 0)
        #expect(result.isVisible)
    }
}
