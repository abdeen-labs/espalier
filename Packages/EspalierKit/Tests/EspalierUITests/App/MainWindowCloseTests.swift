// Closing the main window: it quits Espalier, once the window's own delegate
// has been asked.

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

    private func close(original: (any NSWindowDelegate)? = nil) -> (closes: Bool, quits: Int, isVisible: Bool) {
        let window = NSWindow(contentRect: NSRect(x: -10_000, y: -10_000, width: 100, height: 100), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderBack(nil)
        defer { window.orderOut(nil) }
        let proxy = MainWindowDelegateProxy()
        proxy.original = original
        var quits = 0
        proxy.quit = { quits += 1 }
        let closes = proxy.windowShouldClose(window)
        return (closes, quits, window.isVisible)
    }

    @Test("it quits, and the window stays for the quit guard to ask on")
    func quits() {
        let result = close()
        #expect(!result.closes)
        #expect(result.quits == 1)
        #expect(result.isVisible)
    }

    @Test("a window whose own delegate keeps it open doesn't quit")
    func refused() {
        let refusing = Refusing()
        let result = close(original: refusing)
        #expect(!result.closes)
        #expect(result.quits == 0)
        #expect(result.isVisible)
    }
}
