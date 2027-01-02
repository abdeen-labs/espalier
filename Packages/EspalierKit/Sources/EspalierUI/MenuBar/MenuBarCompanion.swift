// Espalier's side of the menu bar item: it opens and quits the menu bar app
// as the setting says, gives it what the card shows, and does what's clicked
// there.

import AppKit
import EspalierCore
import EspalierSupport
import os

private let logger = Log.logger(category: "menu-bar")

/// The menu bar app inside Espalier's bundle (`Contents/Helpers`).
@MainActor
enum MenuBarApp {
    static let path = "Contents/Helpers/Espalier Menu Bar.app"

    static var url: URL {
        Bundle.main.bundleURL.appending(path: path, directoryHint: .isDirectory)
    }

    static var isInstalled: Bool {
        FileManager.default.fileExists(atPath: url.path(percentEncoded: false))
    }

    private static var running: [NSRunningApplication] {
        guard let identifier = Bundle(url: url)?.bundleIdentifier else {
            return []
        }
        return NSRunningApplication.runningApplications(withBundleIdentifier: identifier).filter { !$0.isTerminated }
    }

    /// Opens it, unless it runs. One that runs from another copy of
    /// Espalier is replaced.
    static func open() async {
        guard isInstalled else {
            return
        }
        let (ours, others) = running.reduce(into: ([NSRunningApplication](), [NSRunningApplication]())) { result, app in
            if app.bundleURL?.standardizedFileURL.path == url.standardizedFileURL.path {
                result.0.append(app)
            } else {
                result.1.append(app)
            }
        }
        for other in others {
            other.forceTerminate()
        }
        guard ours.isEmpty else {
            return
        }
        await AppOpening.open(url, activates: false, createsInstance: !others.isEmpty)
    }

    static func quit() {
        for app in running {
            app.terminate()
        }
    }

    static func forceQuit() {
        for app in running {
            app.forceTerminate()
        }
    }
}

/// Opening one of the two apps from the other.
@MainActor
enum AppOpening {
    /// Returns once it has opened.
    static func open(_ url: URL, activates: Bool, createsInstance: Bool = false) async {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = activates
        configuration.addsToRecentItems = false
        configuration.createsNewApplicationInstance = createsInstance
        if BuildConfiguration.isDebug {
            // A scratch home and the development overrides.
            configuration.environment = ProcessInfo.processInfo.environment.filter {
                $0.key == "HOME" || $0.key == "CFFIXED_USER_HOME" || $0.key.hasPrefix("ESPALIER_")
            }
        }
        do {
            _ = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
        } catch {
            logger.error("Could not open \(url.lastPathComponent, privacy: .public): \(error.localizedDescription, privacy: .public)")
        }
    }
}

/// Keeps the menu bar app current while Espalier runs.
@MainActor
final class MenuBarCompanion {
    /// How long the menu bar app may take to let go of the repositories when
    /// Espalier opens.
    private static let handoverLimit: TimeInterval = 10

    private let app: AppModel
    private let channel: MenuBarChannel
    private var source: MenuBarSource?

    /// Waits for the menu bar app to let go of the repositories.
    static func takeOver(_ channel: MenuBarChannel) async {
        let end = Date(timeIntervalSinceNow: handoverLimit)
        if await channel.lock.acquire(while: { Date.now < end }) {
            return
        }
        logger.error("The menu bar app didn't let go of the repositories; quitting it")
        MenuBarApp.forceQuit()
        let forcedEnd = Date(timeIntervalSinceNow: 1)
        _ = await channel.lock.acquire(while: { Date.now < forcedEnd })
    }

    /// - Parameters:
    ///   - perform: Does what was clicked in the card.
    ///   - quit: Quits Espalier and the menu bar app.
    init(app: AppModel, channel: MenuBarChannel, perform: @escaping (MenuBarRequest) -> Void, quit: @escaping @MainActor () -> Void) {
        self.app = app
        self.channel = channel
        channel.on(.cardOpened) { [weak self] in
            self?.source?.isCardOpen = true
        }
        channel.on(.cardClosed) { [weak self] in
            self?.source?.isCardOpen = false
        }
        channel.on(.request) { [weak channel] in
            if let request = channel?.takeRequest() {
                perform(request)
            }
        }
        channel.on(.quit, quit)
        if let request = channel.takeRequest() {
            perform(request)
        }
        followSetting()
    }

    /// Opens the menu bar app and gives it content, or quits it, as the
    /// setting changes.
    private func followSetting() {
        let isOn = withObservationTracking {
            app.preferences.showsMenuBarItem
        } onChange: { [weak self] in
            Task { @MainActor in
                self?.followSetting()
            }
        }
        if isOn, source == nil {
            source = MenuBarSource(app: app) { [channel] content in
                channel.write(content)
            }
            Task {
                await MenuBarApp.open()
            }
        } else if !isOn {
            source?.stop()
            source = nil
            MenuBarApp.quit()
        }
    }

    /// Espalier is quitting and the item stays: makes sure the menu bar app
    /// runs. Returns whether it goes on with the repositories.
    func handOver() async -> Bool {
        guard app.preferences.showsMenuBarItem, MenuBarApp.isInstalled else {
            return false
        }
        await MenuBarApp.open()
        return true
    }
}
