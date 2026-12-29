// The app delegate. It starts the rolling log file, launches the app model,
// opens the main window (not at login), routes URLs and folders opened from
// outside, reopens the window from the Dock and the menu bar, keeps Espalier
// running after Command-Q while it's in the menu bar, and runs the quit guard
// before Espalier quits.

import AppKit
import EspalierCore
import EspalierFonts
import GitKit
import EspalierSupport
import Observation
import SwiftUI
import os

private let logger = Log.logger(category: "app-delegate")

/// Espalier's application delegate. The app target adopts it with
/// `@NSApplicationDelegateAdaptor`.
@MainActor @Observable
public final class EspalierAppDelegate: NSObject, NSApplicationDelegate {
    /// The running app, once launched.
    public private(set) var launched: LaunchedApp?
    /// Why launching failed, if it did.
    public private(set) var launchError: String?
    /// The Settings scene's pane, shared with the main window.
    public let settingsNavigation = SettingsNavigation()
    /// App updates, started once the main window appears.
    public let updater = Updater()

    /// URLs and folders opened before or after launch.
    @ObservationIgnored let externalEvents = ExternalEventsBridge()
    /// The main window's context, for the quit guard's alert and external
    /// actions.
    @ObservationIgnored weak var mainWindowContext: WindowContext? {
        didSet {
            if let mainWindowContext, mainWindowContext !== oldValue {
                externalEvents.attach(mainWindowContext)
                mainWindowContext.windowDidClose = { [weak self] in
                    self?.mainWindowDidClose()
                }
                let waiting = waitingForMainWindow
                waitingForMainWindow = []
                for action in waiting {
                    action(mainWindowContext)
                }
            }
        }
    }
    /// Opens the main window, or brings it to the front (captured from the
    /// menus' environment, which exists from launch on).
    @ObservationIgnored var openMainWindow: (() -> Void)? {
        didSet {
            guard opensMainWindow else {
                return
            }
            opensMainWindow = false
            Task {
                openMainWindow?()
            }
        }
    }
    /// Whether the main window opens once SwiftUI gives the way to
    /// (`openMainWindow`).
    @ObservationIgnored private var opensMainWindow = false
    /// Set once the user chose to quit, so a second request doesn't ask
    /// again.
    @ObservationIgnored private var isTerminating = false
    /// Whether Espalier runs with no window open.
    private(set) var isInBackground = false
    /// Whether Command-Q hides the app once the main window has closed, so
    /// the app behind comes forward.
    @ObservationIgnored private var hidesOnceClosed = false
    /// What runs once the main window is up.
    @ObservationIgnored private var waitingForMainWindow: [(WindowContext) -> Void] = []
    /// The menu bar item, once launched.
    @ObservationIgnored private var menuBarItem: MenuBarItem?
    @ObservationIgnored private var windowObservers: [any NSObjectProtocol] = []
    /// Keeps the app's appearance on the theme chosen in Settings, once
    /// launched.
    @ObservationIgnored private var themeApplier: ThemeApplier?
    /// Keeps the look on the palette and background tint chosen in
    /// Settings, once launched.
    @ObservationIgnored private var lookApplier: LookApplier?

    override public init() {
        super.init()
    }

    // MARK: Launching

    /// Starts the rolling log file first, so it has the whole run, then
    /// applies the stored theme, look, and Espalier's text input before the
    /// first window opens, and takes over the Apple events for links and
    /// folders before AppKit passes on the one Espalier was launched for.
    public func applicationWillFinishLaunching(_ notification: Notification) {
        if LoginItem.shared.isOn {
            // Logging in opens Espalier without a window.
            WindowRestoration.skip()
        }
        Log.startFileLog()
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "?"
        let build = info?["CFBundleVersion"] as? String ?? "?"
        logger.info("Espalier \(version, privacy: .public) (\(build, privacy: .public)) started, process \(ProcessInfo.processInfo.processIdentifier)")
        ThemeApplier.apply(Preferences.storedTheme(in: PreferenceStore(.standard)), to: NSApplication.shared)
        for failure in BundledFonts.register() {
            logger.error("\(failure, privacy: .public)")
        }
        LookApplier.apply(Look.stored(in: PreferenceStore(.standard)))
        TextInputStyling.install()
        installExternalEventHandlers()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        // Context clicks in every window open Espalier's menus.
        MenuEventRouter.shared.install()
        // Control-P and Control-N move through every list.
        ListNavigationKeys.install()
        // Before launch finishes, so a notification click that launched
        // Espalier reaches it.
        NotificationRouter.shared.install()
        SyntaxHighlighting.defaultHighlighter = TreeSitterHighlighter()
        let isLogin = AppEventSource.isLogin(NSAppleEventManager.shared().currentAppleEvent, opensAtLogin: LoginItem.shared.isOn)
        if LoginItem.shared.isOn {
            // The login item opens it, without a window; macOS reopening
            // the apps that were open would open it a second time.
            NSApp.disableRelaunchOnLogin()
        }
        observeWindows()
        if isLogin {
            isInBackground = true
            DockPresence.update(hasMenuBarItem: PreferenceStore(.standard).getBoolean(PreferenceKey.showsMenuBarItem, false), hasWindow: false)
        } else {
            requestMainWindow()
        }
        Task {
            do {
                let launched = try await AppBootstrap.launch(phonePresentation: PhonePresenter())
                if mainWindowContext == nil, isInBackground {
                    launched.model.setMainWindowVisible(false)
                }
                menuBarItem = MenuBarItem(app: launched.model, delegate: self)
                themeApplier = ThemeApplier(preferences: launched.model.preferences, target: NSApplication.shared)
                lookApplier = LookApplier(preferences: launched.model.preferences)
                self.launched = launched
            } catch {
                logger.error("Launch failed: \(error.localizedDescription, privacy: .public)")
                launchError = error.localizedDescription
            }
        }
    }

    // MARK: Opening

    /// Takes over "open documents" (folders opened from Finder or dropped
    /// on the Dock icon) and "get URL" (`espalier://` and GitHub Desktop
    /// links) from AppKit, the event Espalier was launched for included.
    ///
    /// AppKit's handlers pass both to `application(_:open:)`, and SwiftUI
    /// routes them to a scene first: with the main window open, it closes
    /// that `Window` to open a new instance of its scene for the event, so
    /// the app's last window closes and Espalier quits. With these handlers
    /// SwiftUI never sees the events, and the window stays as it is.
    private func installExternalEventHandlers() {
        let manager = NSAppleEventManager.shared()
        let handler = #selector(handleExternalEvent(_:withReplyEvent:))
        manager.setEventHandler(self, andSelector: handler, forEventClass: AEEventClass(kCoreEventClass), andEventID: AEEventID(kAEOpenDocuments))
        manager.setEventHandler(self, andSelector: handler, forEventClass: AEEventClass(kInternetEventClass), andEventID: AEEventID(kAEGetURL))
    }

    /// Runs the folders or URL an Apple event opens in the main window.
    @objc private func handleExternalEvent(_ event: NSAppleEventDescriptor, withReplyEvent reply: NSAppleEventDescriptor) {
        deliver(ExternalAction.actions(forAppleEvent: event))
    }

    /// Hands the actions to the main window, which runs them once it's up.
    /// When it isn't, Espalier was launched for them: the main window opens
    /// once launching finishes and the menus that can open it are built.
    private func deliver(_ actions: [ExternalAction]) {
        for action in actions {
            externalEvents.deliver(action)
        }
        guard !actions.isEmpty, mainWindowContext == nil else {
            return
        }
        Task {
            if mainWindowContext == nil {
                showMainWindow()
            }
        }
    }

    /// Clicking the Dock icon with no window open shows the main window,
    /// and brings it back when it was closed with Espalier still running, or
    /// hasn't been open since login, whatever other windows are.
    /// Logging in never opens it.
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if AppEventSource.isLogin(NSAppleEventManager.shared().currentAppleEvent, opensAtLogin: LoginItem.shared.isOn) {
            return false
        }
        // One closed while minimized still counts as minimized.
        if let context = mainWindowContext, context.isWindowClosed || context.isWindowHidden {
            context.revealWindow()
            return false
        }
        if !hasVisibleWindows || mainWindowContext == nil {
            showMainWindow()
        }
        return true
    }

    /// Brings Espalier and the main window to the front, opening the window
    /// if it hasn't been, then runs `action` in it.
    func showMainWindow(then action: ((WindowContext) -> Void)? = nil) {
        DockPresence.showIcon()
        // Espalier isn't the active app when its menu bar item is clicked,
        // and `activate()` does nothing unless the active app yields.
        NSApp.activate(ignoringOtherApps: true)
        if let mainWindowContext {
            mainWindowContext.revealWindow()
            action?(mainWindowContext)
            return
        }
        if let action {
            waitingForMainWindow.append(action)
        }
        requestMainWindow()
    }

    /// Opens the main window, now or as soon as SwiftUI can.
    private func requestMainWindow() {
        if let openMainWindow {
            openMainWindow()
        } else {
            opensMainWindow = true
        }
    }

    // MARK: Running without a window

    /// Follows the app's windows opening and closing.
    private func observeWindows() {
        let names = [NSWindow.didBecomeKeyNotification, NSWindow.didChangeOcclusionStateNotification, NSWindow.willCloseNotification]
        windowObservers = names.map { name in
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in
                    self?.updateBackground()
                }
            }
        }
    }

    /// Whether a window of Espalier's is open: showing, or in the Dock.
    private var hasOpenWindow: Bool {
        if let mainWindowContext, mainWindowContext.modals.window != nil, !mainWindowContext.isWindowClosed {
            return true
        }
        return !otherWindows.isEmpty
    }

    /// The windows open besides the main one: Settings, About, and an
    /// update's.
    private var otherWindows: [NSWindow] {
        NSApp.windows.filter { window in
            window !== mainWindowContext?.modals.window && !(window is NSPanel) && window.styleMask.contains(.titled)
                && (window.isVisible || window.isMiniaturized)
        }
    }

    /// Brings `isInBackground` and the Dock icon up to date with the open
    /// windows. While Command-H hides the app its windows don't show, but
    /// they're still open.
    func updateBackground() {
        guard let launched, !NSApp.isHidden else {
            return
        }
        let hasWindow = hasOpenWindow
        if isInBackground == hasWindow {
            isInBackground = !hasWindow
        }
        DockPresence.update(hasMenuBarItem: launched.model.preferences.showsMenuBarItem, hasWindow: hasWindow)
    }

    private func mainWindowDidClose() {
        updateBackground()
        if hidesOnceClosed {
            hidesOnceClosed = false
            NSApp.hide(nil)
        }
    }

    // MARK: Quitting

    /// Whether Command-Q leaves Espalier running: it's in the menu bar, and
    /// there's a window to close.
    var staysAfterQuit: Bool {
        launched.map { BackgroundRunning.staysOpen($0.model) } == true && !isInBackground
    }

    /// Command-Q: closes the windows while Espalier is in the menu bar, and
    /// quits otherwise.
    func quitFromMenu() {
        if staysAfterQuit {
            closeWindows()
        } else {
            AppTermination.quit()
        }
    }

    /// Closes every window and leaves Espalier running. The main window's
    /// delegate hides it (`MainWindowDelegateProxy`).
    private func closeWindows() {
        for window in otherWindows {
            window.close()
        }
        guard let context = mainWindowContext, let window = context.modals.window, !context.isWindowClosed else {
            updateBackground()
            NSApp.hide(nil)
            return
        }
        hidesOnceClosed = true
        _ = window.delegate?.windowShouldClose?(window)
    }

    /// Closing the main window quits (its delegate asks for termination, so
    /// this guard runs first); if it ever closes another way, quitting
    /// follows. Espalier stays open without a window while
    /// `BackgroundRunning` says so, and while it hasn't had its main window
    /// since login.
    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        guard let launched else {
            return !isInBackground
        }
        return mainWindowContext != nil && !BackgroundRunning.staysOpen(launched.model)
    }

    /// Asks first when an operation the user started runs or a commit
    /// message would be lost, then stops the app model. Quitting with "Do
    /// not show this message again" on turns
    /// `confirmQuitWithUnfinishedMessage` off. The Dock's Quit and
    /// Command-Q in the app switcher do as Command-Q does; the menu bar
    /// item, logging out, and an update always quit.
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if !isTerminating, staysAfterQuit, AppEventSource.isDock(NSAppleEventManager.shared().currentAppleEvent) {
            closeWindows()
            return .terminateCancel
        }
        guard let launched else {
            return .terminateNow
        }
        let preferences = launched.model.preferences
        let alert = isTerminating ? nil : QuitGuard.reasons(launched.model).alert(preferences.numberFormat)
        Task {
            if let alert {
                let response = await presentQuitAlert(alert)
                guard response.buttonIndex == 0 else {
                    sender.reply(toApplicationShouldTerminate: false)
                    return
                }
                if response.isSuppressed {
                    preferences.confirmQuitWithUnfinishedMessage = false
                }
            }
            isTerminating = true
            await launched.terminate()
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    /// Writes the rolling log's last batch.
    public func applicationWillTerminate(_ notification: Notification) {
        Log.fileLog?.flushNow()
    }

    /// The quit guard's alert: on the main window when it's showing, else
    /// on its own, app-modally.
    private func presentQuitAlert(_ content: AlertContent) async -> AlertResponse {
        if let context = mainWindowContext, let window = context.modals.window, window.isVisible {
            NSApp.activate()
            return await context.modals.alert(content)
        }
        NSApp.activate()
        return AppModalAlert.run(content)
    }
}
