// How Espalier and its menu bar app reach each other: two processes, so the
// item is there while Espalier is quit. Small files hold what's said, and a
// distributed notification without content says to read them.

import EspalierCore
import EspalierSupport
import Foundation
import os

private let logger = Log.logger(category: "menu-bar")

/// What a click in the card has Espalier do.
nonisolated enum MenuBarRequest: Codable, Equatable {
    case open(RepositoryID, path: String)
    case showHome
}

/// The two processes' ends of the channel.
@MainActor
final class MenuBarChannel {
    enum Message: String {
        /// Espalier wrote new content.
        case content
        case cardOpened, cardClosed
        /// The menu bar app wrote a request.
        case request
        /// Quit Espalier was clicked in the card: both quit.
        case quit
    }

    private struct DatedRequest: Codable {
        var date: Date
        var request: MenuBarRequest
    }

    /// How long a request waits for Espalier to open.
    private static let requestLifetime: TimeInterval = 60

    /// Held by the process that runs the repositories: Espalier while it
    /// runs, else the menu bar app. They write the same files and are the
    /// same Mac to an iPhone.
    let lock: FileLock
    /// Held by the menu bar app that shows the item.
    let menuBarLock: FileLock

    private let directory: URL
    private let name: String
    private var observers: [any NSObjectProtocol] = []

    /// - Parameters:
    ///   - directory: The channel's files.
    ///   - name: Tells the channel's notifications from another's:
    ///     Espalier's bundle identifier.
    init(directory: URL, name: String) {
        self.directory = directory
        self.name = name
        lock = FileLock(directory.appending(path: "lock", directoryHint: .notDirectory))
        menuBarLock = FileLock(directory.appending(path: "menu-bar-lock", directoryHint: .notDirectory))
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        } catch {
            logger.error("Could not make the menu bar's folder: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// The channel of the Espalier at `bundle`. Debug and Release builds
    /// each have their own.
    convenience init(bundle: Bundle) {
        let name = bundle.bundleIdentifier ?? Log.subsystem
        self.init(
            directory: AppDirectories.live(bundle: bundle).applicationSupport
                .appending(path: "Menu Bar", directoryHint: .isDirectory)
                .appending(path: name, directoryHint: .isDirectory),
            name: name
        )
    }

    isolated deinit {
        for observer in observers {
            DistributedNotificationCenter.default().removeObserver(observer)
        }
    }

    // MARK: Messages

    /// The folder is the notifications' object, so an Espalier run with
    /// another home isn't heard.
    private var object: String {
        directory.path(percentEncoded: false)
    }

    private func notification(_ message: Message) -> Notification.Name {
        Notification.Name("\(name).menu-bar.\(message.rawValue)")
    }

    func send(_ message: Message) {
        DistributedNotificationCenter.default().postNotificationName(notification(message), object: object, userInfo: nil, deliverImmediately: true)
    }

    func on(_ message: Message, _ handler: @escaping @MainActor () -> Void) {
        observers.append(DistributedNotificationCenter.default().addObserver(forName: notification(message), object: object, queue: .main) { _ in
            MainActor.assumeIsolated {
                handler()
            }
        })
    }

    // MARK: Files

    private var contentFile: URL {
        directory.appending(path: "content.json", directoryHint: .notDirectory)
    }

    private var requestFile: URL {
        directory.appending(path: "request.json", directoryHint: .notDirectory)
    }

    func write(_ content: MenuBarContent) {
        if write(content, to: contentFile) {
            send(.content)
        }
    }

    func readContent() -> MenuBarContent? {
        read(contentFile)
    }

    /// Leaves `request` for Espalier, which takes it when told or, when it
    /// isn't running, once it has opened.
    func leave(_ request: MenuBarRequest, now: Date = .now) {
        if write(DatedRequest(date: now, request: request), to: requestFile) {
            send(.request)
        }
    }

    /// The request left for Espalier, once. One that Espalier never opened
    /// for is gone.
    func takeRequest(now: Date = .now) -> MenuBarRequest? {
        guard let dated: DatedRequest = read(requestFile) else {
            return nil
        }
        try? FileManager.default.removeItem(at: requestFile)
        return abs(now.timeIntervalSince(dated.date)) < Self.requestLifetime ? dated.request : nil
    }

    private func write(_ value: some Encodable, to file: URL) -> Bool {
        do {
            try JSONEncoder().encode(value).write(to: file, options: .atomic)
            return true
        } catch {
            logger.error("Could not write for the menu bar: \(error.localizedDescription, privacy: .public)")
            return false
        }
    }

    private func read<Value: Decodable>(_ file: URL) -> Value? {
        (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode(Value.self, from: $0) }
    }
}
