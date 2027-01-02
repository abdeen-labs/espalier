// The menu bar app: a process of its own inside Espalier's bundle, with the
// menu bar item and no windows or Dock icon. While Espalier runs, the card
// shows what Espalier says. While Espalier is quit, this app runs the
// repositories itself, so the card and the paired iPhones stay current.

import AppKit
import EspalierCore
import EspalierFonts
import EspalierSupport
import os

private let logger = Log.logger(category: "menu-bar")

/// The menu bar app.
@MainActor
public final class MenuBarAppDelegate: NSObject, NSApplicationDelegate {
    /// Espalier, which this app is in.
    private let espalier: Bundle
    private let defaults: UserDefaults
    private let channel: MenuBarChannel
    private var item: MenuBarItem?

    /// Whether Espalier runs, and who waits for that to change.
    private var isEspalierRunning = false
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var runningObservation: NSKeyValueObservation?

    /// The repositories, while this app runs them.
    private var launched: LaunchedApp?
    private var source: MenuBarSource?
    private var running: Task<Void, Never>?
    private var isQuitting = false
    /// Whether quitting opens the menu bar app again, from the Espalier that
    /// replaced this one.
    private var reopens = false
    private var bundleWatch: (any DispatchSourceFileSystemObject)?
    /// How long an update may take to put the new Espalier in place, and the
    /// old menu bar app to quit for the new one.
    private static let replacementLimit: TimeInterval = 15

    /// Runs the app.
    public static func main() {
        // Espalier.app/Contents/Helpers/Espalier Menu Bar.app
        let url = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        guard let espalier = Bundle(url: url), let identifier = espalier.bundleIdentifier, let defaults = UserDefaults(suiteName: identifier) else {
            logger.error("The menu bar app isn't inside Espalier")
            return
        }
        let delegate = MenuBarAppDelegate(espalier: espalier, defaults: defaults)
        NSApplication.shared.delegate = delegate
        withExtendedLifetime(delegate) {
            NSApplication.shared.run()
        }
    }

    private init(espalier: Bundle, defaults: UserDefaults) {
        self.espalier = espalier
        self.defaults = defaults
        channel = MenuBarChannel(bundle: espalier)
        super.init()
        // What reads the standard defaults finds Espalier's settings.
        if let identifier = espalier.bundleIdentifier {
            UserDefaults.standard.addSuite(named: identifier)
        }
    }

    // MARK: Launching

    public func applicationWillFinishLaunching(_ notification: Notification) {
        Log.startFileLog(name: "Espalier Menu Bar")
        for failure in BundledFonts.register() {
            logger.error("\(failure, privacy: .public)")
        }
        applyLook()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        guard PreferenceStore(defaults).getBoolean(PreferenceKey.showsMenuBarItem, false) else {
            AppTermination.quit()
            return
        }
        Task {
            // One item at a time: after an update, the old app is still
            // quitting when the new one opens.
            let end = Date(timeIntervalSinceNow: Self.replacementLimit)
            guard await channel.menuBarLock.acquire(while: { Date.now < end && !self.isQuitting }) else {
                logger.error("Another menu bar app is running")
                AppTermination.quit()
                return
            }
            showItem()
        }
    }

    private func showItem() {
        SyntaxHighlighting.defaultHighlighter = TreeSitterHighlighter()
        followEspalier()
        watchBundle()
        let item = MenuBarItem(
            content: isEspalierRunning ? channel.readContent() ?? .checking : .checking,
            willOpen: { [weak self] in self?.applyLook() },
            didOpen: { [weak self] isOpen in self?.cardDidOpen(isOpen) },
            perform: { [weak self] in self?.perform($0) }
        )
        self.item = item
        channel.on(.content) { [weak self] in
            if let self, self.launched == nil, let content = self.channel.readContent() {
                self.item?.content = content
            }
        }
        running = Task { [weak self] in
            await self?.run()
        }
    }

    /// The theme, palette, and background tint chosen in Espalier's
    /// Settings.
    private func applyLook() {
        let store = PreferenceStore(defaults)
        ThemeApplier.apply(Preferences.storedTheme(in: store), to: NSApplication.shared)
        LookApplier.apply(Look.stored(in: store))
    }

    // MARK: The repositories

    /// Runs the repositories whenever Espalier doesn't.
    private func run() async {
        while !isQuitting {
            await wait { !self.isEspalierRunning }
            guard !isQuitting else {
                return
            }
            guard await channel.lock.acquire(while: { !self.isEspalierRunning && !self.isQuitting }) else {
                continue
            }
            await start()
            await wait { self.isEspalierRunning }
            if !isQuitting {
                await stop(handsOver: true)
            }
        }
    }

    private func start() async {
        do {
            let launched = try await AppBootstrap.launch(
                bundle: espalier,
                defaults: defaults,
                phonePresentation: PhonePresenter(),
                isHeadless: true
            )
            self.launched = launched
            launched.model.setMainWindowVisible(false)
            let source = MenuBarSource(app: launched.model) { [weak self] content in
                self?.item?.content = content
            }
            source.isCardOpen = item?.isCardOpen == true
            self.source = source
        } catch {
            logger.error("Could not run the repositories: \(error.localizedDescription, privacy: .public)")
        }
    }

    private func stop(handsOver: Bool) async {
        source?.stop()
        source = nil
        let launched = launched
        self.launched = nil
        await launched?.terminate(handsOver: handsOver)
        channel.lock.release()
    }

    // MARK: Following Espalier

    private func followEspalier() {
        runningObservation = NSWorkspace.shared.observe(\.runningApplications, options: [.initial, .new]) { [weak self] _, _ in
            MainActor.assumeIsolated {
                self?.espalierMayHaveChanged()
            }
        }
    }

    private func espalierMayHaveChanged() {
        let isRunning = NSWorkspace.shared.runningApplications.contains {
            $0.bundleIdentifier == espalier.bundleIdentifier && !$0.isTerminated
        }
        if isRunning != isEspalierRunning {
            isEspalierRunning = isRunning
            wakeWaiting()
        }
    }

    /// Waits until `condition` holds, or this app quits.
    private func wait(until condition: () -> Bool) async {
        while !condition(), !isQuitting {
            await withCheckedContinuation { waiting.append($0) }
        }
    }

    private func wakeWaiting() {
        let waiting = waiting
        self.waiting = []
        for continuation in waiting {
            continuation.resume()
        }
    }

    /// Follows Espalier's bundle. Sparkle quits only Espalier and swaps the
    /// bundle with this app running, which then opens again from the new
    /// one. Once Espalier is moved or deleted, this app quits.
    private func watchBundle() {
        let descriptor = open(espalier.bundlePath, O_EVTONLY | O_CLOEXEC)
        guard descriptor >= 0 else {
            return
        }
        let watch = DispatchSource.makeFileSystemObjectSource(fileDescriptor: descriptor, eventMask: [.rename, .delete], queue: .main)
        watch.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                self?.bundleWasReplaced()
            }
        }
        watch.setCancelHandler {
            close(descriptor)
        }
        watch.resume()
        bundleWatch = watch
    }

    private func bundleWasReplaced() {
        bundleWatch?.cancel()
        bundleWatch = nil
        Task {
            // The new one may still be on its way.
            let end = Date(timeIntervalSinceNow: Self.replacementLimit)
            while !isQuitting, !reopens, Date.now < end {
                reopens = FileManager.default.isExecutableFile(atPath: Bundle.main.executablePath ?? "")
                if !reopens {
                    try? await Task.sleep(for: .milliseconds(100))
                }
            }
            logger.info("Espalier was \(self.reopens ? "replaced" : "removed", privacy: .public)")
            AppTermination.quit()
        }
    }

    // MARK: The card

    private func cardDidOpen(_ isOpen: Bool) {
        if launched == nil {
            channel.send(isOpen ? .cardOpened : .cardClosed)
        } else {
            source?.isCardOpen = isOpen
        }
    }

    private func perform(_ action: MenuBarAction) {
        switch action {
        case .open(let key):
            openEspalier(.open(key.repositoryID, path: key.path))
        case .showHome:
            openEspalier(.showHome)
        case .openEspalier:
            openEspalier(nil)
        case .quit:
            if isEspalierRunning {
                // It may have something to ask first, and then quits this
                // app with it.
                channel.send(.quit)
            } else {
                AppTermination.quit()
            }
        }
    }

    private func openEspalier(_ request: MenuBarRequest?) {
        if let request {
            channel.leave(request)
        }
        Task {
            await AppOpening.open(espalier.bundleURL, activates: true)
        }
    }

    // MARK: Quitting

    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !isQuitting else {
            return .terminateLater
        }
        isQuitting = true
        wakeWaiting()
        Task {
            // Launching finishes first, so there's something to stop.
            await running?.value
            await stop(handsOver: reopens || isEspalierRunning)
            if reopens {
                await AppOpening.open(Bundle.main.bundleURL, activates: false, createsInstance: true)
            }
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    public func applicationWillTerminate(_ notification: Notification) {
        Log.fileLog?.flushNow()
    }
}
