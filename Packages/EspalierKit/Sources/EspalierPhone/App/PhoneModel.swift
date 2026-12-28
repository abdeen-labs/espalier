// The app: whether it's paired, the Mac it's paired with, what's asked of
// the user, and where they are in it.

import EspalierLink
import EspalierPhoneData
import EspalierPhoneDesign
import Foundation
import Observation

/// A screen over Home.
nonisolated public enum Route: Hashable, Sendable {
    case work(WorkID)
    case commit(WorkID, sha: String)
    /// The diffs of a piece of work, or of one of its commits, from a file
    /// on; nil starts at the first one not viewed.
    case reader(WorkID, commit: String?, file: FileID?)
    case settings
    case licenses
    /// Pairing with another Mac.
    case pair

    /// The work it's about.
    var work: WorkID? {
        switch self {
        case .work(let work), .commit(let work, _), .reader(let work, _, _): work
        case .settings, .licenses, .pair: nil
        }
    }
}

/// Something the user has to answer, in a card over the app.
nonisolated public enum PhoneQuestion: Equatable, Sendable {
    /// Pair with the Mac whose code was scanned or opened. `replacing` is
    /// the Mac this ends the pairing with.
    case pair(PairingCode, replacing: String?)
    case unpair(macName: String)
    /// Whether to allow notifications, once paired.
    case notifications
    /// A link opened that isn't a pairing code.
    case badLink
}

@Observable
public final class PhoneModel {
    /// The Mac; nil when the app isn't paired.
    public private(set) var link: LinkModel?
    public let pairing: PairingModel
    public let push: PushModel
    public var path: [Route] = [] {
        didSet {
            // The Mac hears what's on screen, down to Home.
            link?.focus(path.last { $0.work != nil }?.work)
        }
    }
    public var question: PhoneQuestion?
    /// The Mac that ended the last pairing, until there's a new one.
    public private(set) var endedMacName: String?

    public var look: Look {
        didSet {
            guard look != oldValue else {
                return
            }
            theme = Theme(look)
            services.defaults.set(look.palette.rawValue, forKey: Self.paletteKey)
            services.defaults.set(look.background.rawValue, forKey: Self.backgroundKey)
            services.shared.setLook(SharedLook(palette: look.palette.rawValue, background: look.background.rawValue))
            onSummaryChange()
        }
    }

    public private(set) var theme: Theme

    @ObservationIgnored private let services: PhoneServices
    @ObservationIgnored private var isActive = false
    @ObservationIgnored private var isRestored = false
    @ObservationIgnored private let closer: ChannelCloser
    /// An ended pairing being deleted, and its goodbye.
    @ObservationIgnored private var leftover: Task<Void, Never>?
    @ObservationIgnored private var goodbye: Task<Void, Never>?

    /// Called when what the widgets show changes.
    @ObservationIgnored public var onSummaryChange: () -> Void = {}
    /// Called when a pairing ends, to end the Live Activity.
    @ObservationIgnored public var onUnpaired: () -> Void = {}

    /// Keeps the app running in the background until some work is done.
    @ObservationIgnored public var runInBackground: (@escaping @MainActor () async -> Void) -> Void = { work in Task { await work() } }

    static let paletteKey = "palette"
    static let backgroundKey = "background-tint"

    public init(services: PhoneServices) {
        self.services = services
        pairing = PairingModel(services: services)
        closer = ChannelCloser(services: services)
        push = PushModel()
        let look = Look(paletteName: services.defaults.string(forKey: Self.paletteKey), backgroundName: services.defaults.string(forKey: Self.backgroundKey))
        self.look = look
        theme = Theme(look)
        push.onChange = { [weak self] in
            self?.registerPushTokens()
        }
        restore()
    }

    /// Takes up the pairing there is. The Keychain can't be read before the
    /// first unlock after a restart, when the system may start the app in
    /// the background; it's asked again when the app comes to the front.
    private func restore() {
        guard !isRestored, let found = try? services.pairings.find().map(Optional.some) ?? .some(nil) else {
            return
        }
        isRestored = true
        if let found {
            adopt(found)
        } else {
            // An unpairing that was cut short may have left some.
            try? FileManager.default.removeItem(at: services.cacheDirectory)
            services.shared.setSummary(nil)
            services.shared.setPushOpener(nil)
        }
    }

    public func now() -> Date {
        services.now()
    }

    /// The app came to the front, or left it.
    public func setActive(_ isActive: Bool) {
        self.isActive = isActive
        if isActive {
            restore()
            link?.connect()
            closer.start()
        } else {
            closer.stop()
            link?.disconnect()
        }
    }

    // MARK: Pairing

    private func adopt(_ pairing: Pairing) {
        services.shared.setPushOpener(PushOpener(pairing))
        let link = LinkModel(pairing, services: services)
        link.pushTokens = { [push] in push.tokens }
        link.onEnd = { [weak self, weak link] in
            if let self, let link, self.link === link {
                end(.byMac)
            }
        }
        link.onBoardChange = { [weak self, weak link] in
            if let self, let link, self.link === link {
                shareSummary(link)
            }
        }
        self.link = link
        Task { await link.open() }
        if isActive {
            link.connect()
        }
    }

    private func shareSummary(_ link: LinkModel) {
        guard let board = link.board else {
            return
        }
        let summary = SharedSummary(board: board, macName: link.pairing.peerName, isAway: link.isAway)
        if summary != services.shared.summary() {
            services.shared.setSummary(summary)
            onSummaryChange()
        }
    }

    /// A link was opened: a pairing code, or a widget's work.
    public func open(_ url: URL) {
        if let work = WorkLink.work(in: url) {
            show(work)
        } else if let code = PairingCode(url: url) {
            // From outside the app, a code always asks: it could be anyone's.
            question = .pair(code, replacing: link?.pairing.peerName)
        } else {
            question = .badLink
        }
    }

    /// A code was scanned or pasted here. It asks only to replace a Mac.
    public func scanned(_ code: PairingCode) {
        guard pairing.state == .ready, question == nil else {
            return
        }
        if let link {
            question = .pair(code, replacing: link.pairing.peerName)
        } else {
            pair(with: code)
        }
    }

    /// Pairs with the Mac whose code it is, in place of the one there is.
    public func pair(with code: PairingCode) {
        question = nil
        if link != nil, path.last != .pair {
            path = [.pair]
        }
        Task {
            guard let new = await pairing.pair(with: code) else {
                return
            }
            do {
                try services.pairings.save(new)
            } catch {
                return pairing.failToKeep(macName: code.macName)
            }
            isRestored = true
            path = []
            if let old = link {
                // Its cache is gone before the new one's is made.
                letGo(old, .byUser)
                await erase(old, .byUser)
            }
            endedMacName = nil
            adopt(new)
            await push.refresh()
            if push.permission == .undecided {
                question = .notifications
            }
        }
    }

    /// Ends the pairing and deletes everything that came with it.
    public func end(_ reason: PairingEnd) {
        guard let link else {
            return
        }
        path = []
        question = nil
        endedMacName = reason == .byMac ? link.pairing.peerName : nil
        letGo(link, reason)
        services.pairings.remove()
        leftover = Task { await erase(link, reason) }
    }

    /// Takes an ended pairing's Mac out of the app: off the screen, the
    /// widgets, and the Lock Screen.
    private func letGo(_ old: LinkModel, _ reason: PairingEnd) {
        if reason == .byUser {
            closer.add(ChannelClosing(old.pairing))
        }
        link = nil
        services.shared.setSummary(nil)
        services.shared.setPushOpener(nil)
        onSummaryChange()
        onUnpaired()
    }

    /// Deletes what an ended pairing's Mac sent, and only then says goodbye
    /// to it, which can take a while.
    private func erase(_ old: LinkModel, _ reason: PairingEnd) async {
        await old.erase()
        guard reason == .byUser else {
            return old.disconnect()
        }
        goodbye = Task {
            if await old.sayGoodbye() {
                closer.remove(ChannelClosing(old.pairing))
            } else {
                closer.run()
            }
        }
    }

    /// Waits for what an ended pairing leaves to do, for tests.
    func settle() async {
        await leftover?.value
        await goodbye?.value
        await closer.settle()
        await link?.settle()
    }

    // MARK: Push tokens

    /// Gives the relay the tokens there are. In the background, where the
    /// system starts the app when a Live Activity has a token, that takes a
    /// short connection of its own.
    private func registerPushTokens() {
        guard let link else {
            return
        }
        if isActive {
            Task { await link.registerPushTokens() }
        } else {
            runInBackground { await link.registerPushTokensAway() }
        }
    }

    // MARK: Going places

    /// Opens a piece of work, from a notification or the widget.
    public func show(_ work: WorkID) {
        guard link != nil, path.last?.work != work else {
            return
        }
        question = nil
        path = [.work(work)]
    }
}
