import EspalierLink
import EspalierSupport
import Foundation
import Observation
import os

private let logger = Log.logger(category: "phone")

/// An iPhone paired with this Mac, as Settings shows it.
public struct PairedPhone: Sendable, Equatable, Identifiable {
    public enum Status: Sendable, Equatable {
        /// Its app is open now.
        case connected
        /// It isn't, and when it last was, if it's known.
        case away(lastSeen: Date?)
        /// This Mac can't reach the relay.
        case macOffline
    }

    public let id: ChannelID
    public var name: String
    public var pairedAt: Date
    public var status: Status

    public init(id: ChannelID, name: String, pairedAt: Date, status: Status) {
        self.id = id
        self.name = name
        self.pairedAt = pairedAt
        self.status = status
    }
}

/// How the pairing the user started is going.
public enum PhonePairingState: Sendable, Equatable {
    /// Reaching the relay, before the code works.
    case preparing
    /// The relay can't be reached, so a code wouldn't work; it goes on
    /// trying.
    case unreachable
    /// The code shows, until it expires.
    case showingCode(URL, expires: Date)
    /// An iPhone answered.
    case finishing
    case paired(name: String)
    case expired
    /// It couldn't finish. The code is used up.
    case failed
}

/// The iPhones paired with this Mac: pairing and unpairing them, and the
/// services that keep them current (`PhoneFeed`, `PhoneNotifier`, and a
/// `PhoneLink` for each), which run only while there's one.
///
/// A pairing's keys are in the Keychain, an item for each; the settings have
/// only their channels' names, so a Mac without an iPhone never reads the
/// Keychain for this.
@MainActor @Observable
public final class PhoneModel {
    /// The Keychain items' service.
    nonisolated static let secretService = "Espalier - iPhone"
    /// How long a new pairing's channel may take to open.
    private static let connectionLimit: Duration = .seconds(20)
    /// How long the code's channel stays open for the welcome to arrive.
    private static let farewellLimit: Duration = .seconds(5)
    /// How long the relay may take to forget the code's channel.
    private static let closingLimit: Duration = .seconds(5)
    /// How long telling an iPhone that it's unpaired may take.
    private static let unpairingLimit: Duration = .seconds(5)
    /// How long sleep and quitting wait, twice (`PhoneFeed.leave`).
    private static let sleepLimit: Duration = .seconds(5)
    private static let quitLimit: Duration = .seconds(2)

    /// The paired iPhones, in the order they were paired.
    public private(set) var phones: [PairedPhone] = []
    /// The pairing in progress, or how the last one ended until it's
    /// dismissed (`cancelPairing()`).
    public private(set) var pairing: PhonePairingState?

    /// Whether this build can pair iPhones: it has a relay.
    public var isAvailable: Bool {
        environment.phone.relay != nil
    }

    /// Whether an iPhone is paired. Espalier's background services don't
    /// pause then.
    public var isPaired: Bool {
        !phones.isEmpty
    }

    @ObservationIgnored private weak var app: AppModel?
    @ObservationIgnored private let environment: AppEnvironment
    @ObservationIgnored private let store: PreferenceStore
    @ObservationIgnored let feed: PhoneFeed
    @ObservationIgnored let notifier: PhoneNotifier
    @ObservationIgnored private(set) var links: [PhoneLink] = []
    /// The task that waits for an iPhone to answer the code that shows.
    @ObservationIgnored private var pairingTask: Task<Void, Never>?
    @ObservationIgnored private var pairingID: UUID?
    /// The pairings canceled after an iPhone answered, which are undone.
    @ObservationIgnored private var canceledPairings: Set<UUID> = []
    /// Has the relay forget the channels of the iPhones unpaired here.
    @ObservationIgnored let closings: PhoneClosings
    /// The iPhones being told they're unpaired.
    @ObservationIgnored private var unpairing: [UUID: Task<Void, Never>] = [:]
    /// Keeps App Nap away while an iPhone is paired.
    @ObservationIgnored private var activity: (any NSObjectProtocol)?
    @ObservationIgnored private var isAway = false

    init(app: AppModel, environment: AppEnvironment) {
        self.app = app
        self.environment = environment
        store = PreferenceStore(environment.defaults.defaults)
        closings = PhoneClosings(environment: environment)
        feed = PhoneFeed(app: app, environment: environment)
        notifier = PhoneNotifier(app: app, environment: environment)
        feed.links = { [weak self] in self?.links ?? [] }
        notifier.links = { [weak self] in self?.links ?? [] }
        feed.onUpdate = { [weak self] work, details in
            self?.notifier.update(work, details)
        }
    }

    // MARK: The pairings

    /// Reads the pairings and connects to each, at launch.
    func load() async {
        await closings.load()
        let channels = store.getStringArray(PreferenceKey.pairedPhones)
        guard !channels.isEmpty else {
            return
        }
        for pairing in await Self.readPairings(channels, environment.secrets) {
            links.append(makeLink(pairing))
        }
        linksDidChange()
        for link in links {
            link.start()
        }
    }

    @concurrent
    private static func readPairings(_ channels: [String], _ secrets: any SecretStore) async -> [Pairing] {
        channels.compactMap { channel in
            do {
                return try secrets.secret(service: secretService, account: channel).map {
                    try JSONDecoder().decode(Pairing.self, from: Data($0.utf8))
                }
            } catch {
                // It stays in the list: the Keychain may only be locked.
                logger.error("Could not read an iPhone's pairing: \(error.localizedDescription, privacy: .public)")
                return nil
            }
        }
    }

    private func keep(_ pairing: Pairing) throws {
        let secret = String(decoding: try JSONEncoder().encode(pairing), as: UTF8.self)
        let channel = pairing.channel.description
        try environment.secrets.setSecret(secret, service: Self.secretService, account: channel)
        store.setStringArray(PreferenceKey.pairedPhones, store.getStringArray(PreferenceKey.pairedPhones) + [channel])
    }

    private func forget(_ pairing: Pairing) {
        let channel = pairing.channel.description
        store.setStringArray(PreferenceKey.pairedPhones, store.getStringArray(PreferenceKey.pairedPhones).filter { $0 != channel })
        do {
            try environment.secrets.deleteSecret(service: Self.secretService, account: channel)
        } catch {
            logger.error("Could not delete an iPhone's pairing: \(error.localizedDescription, privacy: .public)")
        }
    }

    private func makeLink(_ pairing: Pairing) -> PhoneLink {
        let link = PhoneLink(pairing, environment: environment)
        link.delegate = self
        return link
    }

    /// The pairings changed: starts the services with the first and stops
    /// them with the last.
    private func linksDidChange() {
        updatePhones()
        if links.isEmpty {
            feed.stop()
            notifier.stop()
            environment.phone.power?.stop()
            if let activity {
                ProcessInfo.processInfo.endActivity(activity)
            }
            activity = nil
        } else if !feed.isRunning {
            feed.start()
            environment.phone.power?.start(
                willSleep: { [weak self] in await self?.macWillSleep() },
                didWake: { [weak self] in self?.macDidWake() }
            )
            activity = ProcessInfo.processInfo.beginActivity(
                options: .userInitiatedAllowingIdleSystemSleep,
                reason: "Syncing with paired iPhone"
            )
        }
        app?.shownElsewhereDidChange()
    }

    private func updatePhones() {
        let phones = links.map { link in
            PairedPhone(
                id: link.pairing.id,
                name: link.pairing.peerName,
                pairedAt: link.pairing.pairedAt,
                status: link.connection != .connected ? .macOffline : link.isPhoneConnected ? .connected : .away(lastSeen: link.lastSeen)
            )
        }
        if phones != self.phones {
            self.phones = phones
        }
    }

    // MARK: Pairing

    /// Shows a code for an iPhone to scan (`pairing`), in place of the one
    /// that shows.
    public func startPairing() {
        guard let relay = environment.phone.relay else {
            return
        }
        cancelPairing()
        let id = UUID()
        pairingID = id
        pairing = .preparing
        let invitation = PairingInvitation(relay: relay, macName: environment.phone.macName(), now: environment.scheduler.now)
        pairingTask = Task { [weak self] in
            await self?.pair(invitation, id)
        }
    }

    /// Stops pairing; the code doesn't work any more. An iPhone that has
    /// answered isn't paired after all.
    public func cancelPairing() {
        if pairing == .finishing, let pairingID {
            canceledPairings.insert(pairingID)
        }
        leavePairing()
    }

    /// Stops pairing, unless an iPhone has answered: that finishes.
    private func leavePairing() {
        if pairing != .finishing {
            pairingTask?.cancel()
        }
        pairingTask = nil
        pairingID = nil
        pairing = nil
    }

    /// Sets how pairing `id` is going, unless the user went on to another.
    private func setPairing(_ state: PhonePairingState, _ id: UUID) {
        if pairingID == id {
            pairing = state
        }
    }

    /// Waits on the code's channel for an iPhone's answer, until the code
    /// expires, and pairs with it.
    private func pair(_ invitation: PairingInvitation, _ id: UUID) async {
        let scheduler = environment.scheduler
        let relay = environment.phone.connect(invitation.endpoint)
        let expiry = Task { [weak self] in
            try await scheduler.sleep(for: .seconds(invitation.expires.timeIntervalSince(scheduler.now)))
            self?.setPairing(.expired, id)
            // `answer` returns once the connection is over.
            try? await relay.closeChannel()
            await relay.stop()
        }
        await relay.start()
        await answer(invitation, relay, id, expiry)
        canceledPairings.remove(id)
        expiry.cancel()
        // In a task of its own: this one may have been cancelled.
        await Task {
            await wait(atMost: Self.closingLimit, scheduler) {
                try? await relay.closeChannel()
            }
            await relay.stop()
        }.value
    }

    private func answer(_ invitation: PairingInvitation, _ relay: any RelayLink, _ id: UUID, _ expiry: Task<Void, any Error>) async {
        var invitation = invitation
        for await event in relay.events {
            switch event {
            case .connected:
                setPairing(.showingCode(invitation.code.url, expires: invitation.expires), id)
            case .frame(let frame):
                let pairing: Pairing
                let welcome: Data
                do {
                    (pairing, welcome) = try invitation.accept(frame, now: environment.scheduler.now)
                } catch {
                    logger.error("Could not read an iPhone's answer to a pairing code: \(String(describing: error), privacy: .public)")
                    continue
                }
                expiry.cancel()
                setPairing(.finishing, id)
                let isPaired = await finish(pairing, welcome, relay, id)
                setPairing(isPaired ? .paired(name: pairing.peerName) : .failed, id)
                // The iPhone leaves the code's channel once it has the
                // welcome.
                if isPaired {
                    await wait(atMost: Self.farewellLimit, environment.scheduler) {
                        for await event in relay.events where event == .peer(connected: false) {
                            break
                        }
                    }
                }
                return
            case .disconnected:
                if self.pairing != .expired {
                    setPairing(.unreachable, id)
                }
            case .refused:
                if self.pairing != .expired {
                    setPairing(.failed, id)
                }
                return
            case .peer, .pushKinds, .snapshot:
                break
            }
        }
    }

    /// Keeps the pairing, opens its own channel, and then welcomes the
    /// iPhone, which goes there. Without the channel there's no pairing, nor
    /// when the user cancels meanwhile.
    private func finish(_ pairing: Pairing, _ welcome: Data, _ relay: any RelayLink, _ id: UUID) async -> Bool {
        do {
            try keep(pairing)
        } catch {
            logger.error("Could not keep an iPhone's pairing: \(error.localizedDescription, privacy: .public)")
            return false
        }
        let link = makeLink(pairing)
        link.start()
        await wait(atMost: Self.connectionLimit, environment.scheduler) {
            await link.waitUntilConnected()
        }
        do {
            guard link.connection == .connected else {
                throw LinkError.notConnected
            }
            guard !canceledPairings.contains(id) else {
                throw CancellationError()
            }
            // Before the welcome: the iPhone asks for the board at once.
            links.append(link)
            linksDidChange()
            try await relay.send(welcome)
            guard !canceledPairings.contains(id) else {
                throw CancellationError()
            }
            return true
        } catch {
            logger.error("Could not finish pairing an iPhone: \(String(describing: error), privacy: .public)")
            end(link)
            return false
        }
    }

    // MARK: Unpairing

    /// Unpairs an iPhone: forgets its keys at once, tells it if it's there,
    /// and has the relay forget the channel and the snapshot on it, however
    /// long the relay takes to be reached (`PhoneClosings`).
    public func unpair(_ id: ChannelID) {
        if let link = links.first(where: { $0.pairing.id == id }) {
            end(link)
        }
    }

    private func end(_ link: PhoneLink) {
        // Kept before the pairing goes, so there's no time when neither is.
        let closing = closings.keep(link.pairing)
        remove(link)
        let task = UUID()
        unpairing[task] = Task {
            await link.end(limit: Self.unpairingLimit)
            closings.start(closing)
            unpairing[task] = nil
        }
    }

    private func remove(_ link: PhoneLink) {
        link.delegate = nil
        forget(link.pairing)
        notifier.forget(link.pairing.id)
        if links.contains(where: { $0 === link }) {
            links.removeAll { $0 === link }
            linksDidChange()
        }
    }

    // MARK: Sleeping, waking, and quitting

    private func macWillSleep() async {
        guard !isAway else {
            return
        }
        isAway = true
        await leave(.asleep, limit: Self.sleepLimit)
    }

    private func macDidWake() {
        guard isAway else {
            return
        }
        isAway = false
        for link in links {
            link.start()
        }
        closings.retry()
        feed.cameBack()
    }

    /// Espalier is quitting: leaves the iPhones, and gives unpairing ones a
    /// moment to finish (what doesn't goes on at the next launch). When it
    /// hands over to another process, that one takes up the channels, and the
    /// Live Activities go on.
    func quit(handsOver: Bool = false) async {
        leavePairing()
        async let closed: Void = closeChannels()
        if isPaired {
            isAway = true
            if handsOver {
                await stopLinks()
            } else {
                await leave(.quit, limit: Self.quitLimit)
            }
        }
        await closed
        feed.stop()
        notifier.stop()
        environment.phone.power?.stop()
    }

    private func closeChannels() async {
        guard !unpairing.isEmpty || !closings.isEmpty else {
            return
        }
        await wait(atMost: Self.quitLimit, environment.scheduler) {
            while let task = self.unpairing.values.first {
                await task.value
            }
            await self.closings.idle()
        }
        closings.stop()
    }

    /// Leaves each iPhone its last snapshot, and the relay, so the iPhone
    /// knows at once that the Mac isn't there.
    private func leave(_ absence: MacAbsence, limit: Duration) async {
        leavePairing()
        notifier.endActivities()
        await feed.leave(absence, limit: limit)
        await stopLinks()
    }

    private func stopLinks() async {
        let links = links
        await wait(atMost: .seconds(1), environment.scheduler) {
            for link in links {
                await link.stop()
            }
        }
    }

    // MARK: Waiting

    /// Waits until nothing loads, and what was sent has gone (for tests).
    func idle() async {
        await feed.idle()
        for link in links {
            await link.sent()
        }
        while let task = unpairing.values.first {
            await task.value
        }
        await closings.idle()
    }
}

extension PhoneModel: PhoneLinkDelegate {
    func linkDidChange(_ link: PhoneLink) {
        updatePhones()
        guard links.contains(where: { $0 === link }) else {
            return
        }
        feed.linkDidChange(link)
        notifier.updateActivities()
    }

    func link(_ link: PhoneLink, received message: PhoneMessage) {
        guard links.contains(where: { $0 === link }) else {
            return
        }
        switch message {
        case .appeared:
            feed.linkDidChange(link)
            notifier.phoneDidAppear(link)
        case .focused:
            feed.focusDidChange(link)
        case .request(let id, let request):
            feed.answer(request, id, for: link)
        case .setViewed(let work, let file, let contentID, let viewed):
            feed.setViewed(viewed, file, contentID: contentID, in: work)
        case .unpaired:
            end(link)
        }
    }

    func linkDidEnd(_ link: PhoneLink) {
        guard links.contains(where: { $0 === link }) else {
            return
        }
        logger.info("An iPhone unpaired")
        remove(link)
        Task { await link.stop() }
    }
}
