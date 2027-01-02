// The app delegate. It starts the rolling log file, launches the app model,
// opens the main window (not at login), routes URLs and folders opened from
// outside, reopens the window from the Dock, does what's clicked in the menu
// bar, and runs the quit guard before Espalier quits.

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
    /// Whether logging in opened Espalier, without its window.
    @ObservationIgnored private var opensWithoutWindow = false
    /// Whether the menu bar app quits with Espalier, as Quit Espalier in its
    /// card asks.
    @ObservationIgnored private var quitsMenuBar = false
    /// What runs once the main window is up.
    @ObservationIgnored private var waitingForMainWindow: [(WindowContext) -> Void] = []
    /// The channel to the menu bar app, whose lock Espalier holds while it
    /// runs.
    @ObservationIgnored private let menuBarChannel = MenuBarChannel(bundle: .main)
    /// Keeps the menu bar app current, once launched.
    @ObservationIgnored private var menuBar: MenuBarCompanion?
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
        if isLogin {
            opensWithoutWindow = true
            if PreferenceStore(.standard).getBoolean(PreferenceKey.showsMenuBarItem, false), MenuBarApp.isInstalled {
                // The menu bar item is all there is to show.
                Task {
                    await MenuBarApp.open()
                    AppTermination.quit()
                }
                return
            }
        } else {
            requestMainWindow()
        }
        Task {
            await MenuBarCompanion.takeOver(menuBarChannel)
            do {
                let launched = try await AppBootstrap.launch(phonePresentation: PhonePresenter())
                if mainWindowContext == nil, opensWithoutWindow {
                    launched.model.setMainWindowVisible(false)
                }
                menuBar = MenuBarCompanion(
                    app: launched.model,
                    channel: menuBarChannel,
                    perform: { self.perform($0) },
                    quit: {
                        self.quitsMenuBar = true
                        AppTermination.quit()
                    }
                )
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

    /// Clicking the Dock icon with no window open shows the main window, and
    /// so it does when that hasn't been open since login, whatever other
    /// windows are.
    /// Logging in never opens it.
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if AppEventSource.isLogin(NSAppleEventManager.shared().currentAppleEvent, opensAtLogin: LoginItem.shared.isOn) {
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

    /// Does what was clicked in the menu bar's card.
    private func perform(_ request: MenuBarRequest) {
        switch request {
        case .open(let repository, let path):
            showMainWindow { $0.actions.perform(.openWork(WorktreeKey(repositoryID: repository, path: path), place: nil)) }
        case .showHome:
            showMainWindow { $0.actions.perform(.showHome) }
        }
    }

    /// Opens the main window, now or as soon as SwiftUI can.
    private func requestMainWindow() {
        if let openMainWindow {
            openMainWindow()
        } else {
            opensMainWindow = true
        }
    }

    // MARK: Quitting

    /// Closing the main window quits (its delegate asks for termination, so
    /// this guard runs first); if it ever closes another way, quitting
    /// follows. Espalier stays open without a window while it hasn't had its
    /// main window since login.
    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        mainWindowContext != nil || !opensWithoutWindow
    }

    /// Asks first when an operation the user started runs or a commit
    /// message would be lost, then stops the app model. Quitting with "Do
    /// not show this message again" on turns
    /// `confirmQuitWithUnfinishedMessage` off. The menu bar item stays,
    /// unless it asked to quit or the user is logging out.
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let launched else {
            return .terminateNow
        }
        let isLoggingOut = AppEventSource.isLogout(NSAppleEventManager.shared().currentAppleEvent)
        let preferences = launched.model.preferences
        let alert = isTerminating ? nil : QuitGuard.reasons(launched.model).alert(preferences.numberFormat)
        Task {
            if let alert {
                let response = await presentQuitAlert(alert)
                guard response.buttonIndex == 0 else {
                    quitsMenuBar = false
                    sender.reply(toApplicationShouldTerminate: false)
                    return
                }
                if response.isSuppressed {
                    preferences.confirmQuitWithUnfinishedMessage = false
                }
            }
            isTerminating = true
            let staysInMenuBar = quitsMenuBar || isLoggingOut ? false : await menuBar?.handOver() ?? false
            await launched.terminate(handsOver: staysInMenuBar)
            if quitsMenuBar {
                MenuBarApp.quit()
            }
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
            // Forced, as the menu bar's card asks while another app is in
            // front.
            NSApp.activate(ignoringOtherApps: true)
            return await context.modals.alert(content)
        }
        NSApp.activate(ignoringOtherApps: true)
        return AppModalAlert.run(content)
    }
}
