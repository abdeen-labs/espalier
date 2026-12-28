// The Mac, as this iPhone knows it: the connection while the app is in
// front, the board and the work opened from it, and the questions asked.
// What it shows is what it last received, from the disk until the Mac
// answers.

import EspalierLink
import EspalierPhoneData
import Foundation
import Observation
import os

nonisolated private let logger = Logger(subsystem: "dev.abdeen.espalier.ios", category: "link")

@Observable
public final class LinkModel {
    public private(set) var pairing: Pairing
    public private(set) var status: LinkStatus = .connecting
    public private(set) var board: Board?
    /// The work opened or received, as the Mac last said it was.
    public private(set) var details: [WorkID: WorkDetail] = [:]
    /// Whether what's on disk has been read, so an empty board means there
    /// is none.
    public private(set) var isLoaded = false
    /// Grows each time the Mac is there again: what failed for want of it
    /// asks again.
    public private(set) var liveCount = 0

    private var notes = PhoneNotes()
    /// The piece of work on screen.
    private var focused: WorkID?

    @ObservationIgnored private let services: PhoneServices
    @ObservationIgnored private let cache: LinkCache
    @ObservationIgnored private let codec: LinkCodec
    @ObservationIgnored private var connection: (any LinkConnection)?
    @ObservationIgnored private var isRelayReady = false
    /// Whether this connection has reached the Mac. `status` stays live
    /// while the app is in the background, without a connection.
    @ObservationIgnored private var hasReachedMac = false
    @ObservationIgnored private var reading: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?
    @ObservationIgnored private var sending: Task<Void, Never>?
    @ObservationIgnored private var peerGrace: Task<Void, Never>?
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private var opening: Task<Void, Never>?
    @ObservationIgnored private var hasNetwork = true
    @ObservationIgnored private var hasEnded = false
    @ObservationIgnored private var failures = 0
    @ObservationIgnored private var replies: [LinkRequestID: CheckedContinuation<LinkReply, any Error>] = [:]
    @ObservationIgnored private var asking: [String: Task<LinkReply, any Error>] = [:]

    /// The push tokens to give the relay each time it's there.
    @ObservationIgnored var pushTokens: () -> [PushToken] = { [] }
    /// Called when the Mac or the relay ends the pairing.
    @ObservationIgnored var onEnd: () -> Void = {}
    /// Called when the board, or whether it's current, changes.
    @ObservationIgnored var onBoardChange: () -> Void = {}

    /// How long the Mac has to answer.
    static let replyTimeout = Duration.seconds(20)
    /// How long the Mac can be gone, as while it changes networks, before
    /// it's away.
    static let peerGracePeriod = Duration.seconds(4)
    /// Failed connections in a row before the relay counts as out of reach.
    static let failureLimit = 3
    /// How old a board can be and still pass for what's happening now while
    /// the app connects.
    static let freshness: TimeInterval = 120

    public init(_ pairing: Pairing, services: PhoneServices) {
        self.pairing = pairing
        self.services = services
        cache = LinkCache(root: services.cacheDirectory, channel: pairing.channel)
        codec = LinkCodec(pairing)
    }

    // MARK: Connecting

    /// Reads what's on disk, once.
    public func open() async {
        if let opening {
            return await opening.value
        }
        let task = Task {
            let cached = await cache.open()
            guard !hasEnded else {
                return
            }
            board = cached.board
            details = cached.details
            notes = cached.notes
            if let absence = cached.notes.absence, status == .connecting {
                status = .away(absence)
            }
            isLoaded = true
            onBoardChange()
        }
        opening = task
        await task.value
    }

    /// Connects, and stays connected until `disconnect()`.
    public func connect() {
        guard connection == nil, !hasEnded else {
            return
        }
        let connection = services.connect(RelayEndpoint(pairing, side: .phone))
        self.connection = connection
        hasReachedMac = false
        failures = 0
        reading = Task {
            // What's on disk first: what comes is compared with it.
            await open()
            await connection.start()
            for await event in connection.events {
                await handle(event)
            }
        }
        watching = Task {
            for await isUp in services.reachability() {
                networkChanged(isUp)
            }
        }
    }

    /// Lets the connection go: the app left the front.
    public func disconnect() {
        guard let connection else {
            return
        }
        self.connection = nil
        isRelayReady = false
        reading?.cancel()
        watching?.cancel()
        peerGrace?.cancel()
        failRequests()
        Task { await connection.stop() }
    }

    /// Tries at once, when it's waiting to.
    public func retry() {
        guard let connection else {
            return connect()
        }
        status = .connecting
        failures = 0
        Task { await connection.retryNow() }
    }

    private func networkChanged(_ isUp: Bool) {
        hasNetwork = isUp
        if !isUp {
            if !isRelayReady {
                setStatus(.offline)
            }
        } else if status == .offline {
            retry()
        }
    }

    private func setStatus(_ new: LinkStatus) {
        guard status != new else {
            return
        }
        status = new
        switch new {
        case .live: note { $0.absence = nil }
        case .away(let absence): note { $0.absence = absence }
        case .connecting, .offline, .unreachable: break
        }
        onBoardChange()
    }

    // MARK: Events

    private func handle(_ event: RelayEvent) async {
        guard !hasEnded else {
            return
        }
        switch event {
        case .connected(let relay):
            isRelayReady = true
            failures = 0
            await codec.beginSession()
            await registerPushTokens()
            if relay.isPeerConnected {
                becomeLive()
            } else {
                // The snapshot that follows may say why.
                setStatus(.away(LinkAbsence(since: relay.peerLastSeen, reason: knownReason(since: relay.peerLastSeen))))
            }
        case .disconnected:
            isRelayReady = false
            peerGrace?.cancel()
            failRequests()
            failures += 1
            setStatus(!hasNetwork ? .offline : failures >= Self.failureLimit ? .unreachable : .connecting)
        case .peer(let isConnected):
            if isConnected {
                becomeLive()
            } else if status == .live {
                peerGrace?.cancel()
                peerGrace = Task {
                    try? await services.sleep(Self.peerGracePeriod)
                    if !Task.isCancelled {
                        macLeft(nil)
                    }
                }
            }
        case .pushKinds:
            break
        case .frame(let frame):
            do {
                if let message = try await codec.message(frame), !hasEnded {
                    receive(message)
                }
            } catch {
                logger.error("Dropped a frame: \(String(describing: error), privacy: .public)")
            }
        case .snapshot(let sealed):
            do {
                let snapshot = try await codec.snapshot(sealed)
                if !hasEnded {
                    receive(snapshot)
                }
            } catch {
                logger.error("Dropped a snapshot: \(String(describing: error), privacy: .public)")
            }
        case .refused(let refusal):
            isRelayReady = false
            connection = nil
            watching?.cancel()
            failRequests()
            switch refusal {
            case .replaced:
                setStatus(.unreachable)
            case .unauthorized, .noChannel, .closed:
                onEnd()
            }
        }
    }

    /// Why the Mac left, when it said so at about that time.
    private func knownReason(since: Date?) -> MacAbsence? {
        guard let known = notes.absence, let left = known.since, let since, abs(left.timeIntervalSince(since)) < 60 else {
            return nil
        }
        return known.reason
    }

    private func becomeLive() {
        peerGrace?.cancel()
        hasReachedMac = true
        setStatus(.live)
        liveCount += 1
        post(.appeared)
        if let focused {
            post(.focused(focused))
        }
        for mark in notes.marks {
            post(mark.message)
        }
    }

    private func macLeft(_ reason: MacAbsence?) {
        failRequests()
        setStatus(.away(LinkAbsence(since: services.now(), reason: reason)))
    }

    private func receive(_ message: MacMessage) {
        if isRelayReady, status != .live, !isLeaving(message) {
            // It said it was leaving, and is still there.
            becomeLive()
        }
        switch message {
        case .board(let board): accept(board)
        case .work(let detail): accept(detail)
        case .reply(let id, let reply): replies.removeValue(forKey: id)?.resume(returning: reply)
        case .leaving(let reason): macLeft(reason)
        case .unpaired: onEnd()
        }
    }

    private func isLeaving(_ message: MacMessage) -> Bool {
        switch message {
        case .leaving, .unpaired: true
        default: false
        }
    }

    private func receive(_ snapshot: LinkSnapshot) {
        // One older than what's here is out of date, or played back.
        if let board, snapshot.board.asOf < board.asOf {
            return
        }
        accept(snapshot.board)
        for detail in snapshot.details {
            accept(detail)
        }
        let diffs = snapshot.diffs.filter { diff in
            details[diff.work]?.files.contains { $0.id == diff.diff.file && $0.contentID == diff.diff.contentID } ?? false
        }
        save { cache in
            for diff in diffs {
                await cache.save(diff.diff, work: diff.work)
            }
        }
        if case .away(let absence) = status, let reason = snapshot.absence {
            setStatus(.away(LinkAbsence(since: absence.since ?? snapshot.board.asOf, reason: reason)))
        }
    }

    // MARK: The board

    private func accept(_ new: Board) {
        if let board, new.asOf < board.asOf {
            return
        }
        board = new
        let work = Set(new.work.map(\.id))
        details = details.filter { work.contains($0.key) || $0.key == focused }
        note { notes in
            notes.marks.removeAll { !work.contains($0.work) }
            notes.seen = notes.seen.filter { entry in work.contains(WorkID(rawValue: entry.key)) }
        }
        if let focused {
            markSeen(focused)
        }
        save { await $0.save(new) }
        onBoardChange()
    }

    /// Whether the board is of a moment past, so nothing on it is happening
    /// now.
    public var isAway: Bool {
        switch status {
        case .live: false
        case .away, .offline, .unreachable: true
        case .connecting: board.map { services.now().timeIntervalSince($0.asOf) > Self.freshness } ?? false
        }
    }

    public var overview: BoardOverview? {
        board.map { board in
            BoardOverview(board, isAway: isAway, unseenCount: board.work.count(where: isUnseen))
        }
    }

    public func card(_ work: WorkID) -> WorkCard? {
        board?.work.first { $0.id == work }
    }

    /// Whether work had activity since it was last open here, or since
    /// pairing when it never was.
    public func isUnseen(_ card: WorkCard) -> Bool {
        guard let activity = card.lastActivity ?? card.lastChanged else {
            return false
        }
        return activity > notes.seen[card.id.rawValue] ?? pairing.pairedAt
    }

    private func markSeen(_ work: WorkID) {
        guard let card = card(work), let activity = card.lastActivity ?? card.lastChanged, isUnseen(card) else {
            return
        }
        note { $0.seen[work.rawValue] = activity }
    }

    // MARK: A piece of work

    /// The piece of work on screen: the Mac sends its changes, and it's
    /// seen. Nil once none is.
    public func focus(_ work: WorkID?) {
        guard focused != work else {
            return
        }
        focused = work
        if let work {
            markSeen(work)
        }
        if status == .live {
            post(.focused(work))
        }
    }

    /// Asks the Mac for a piece of work's detail; what's here stays until it
    /// comes.
    public func refresh(_ work: WorkID) async throws(LinkRequestFailure) {
        guard case .work(let detail) = try await ask(.work(work)) else {
            throw .failed
        }
        accept(detail)
    }

    private func accept(_ detail: WorkDetail) {
        if let known = details[detail.id], detail.asOf < known.asOf {
            return
        }
        details[detail.id] = detail
        let settled = notes.marks.filter { $0.work == detail.id && $0.isSettled(by: detail) }
        if !settled.isEmpty {
            note { $0.marks.removeAll { settled.contains($0) } }
        }
        save { await $0.save(detail) }
    }

    /// A piece of work's files as they're listed and read, folder by folder,
    /// with the marks made here on them.
    public func files(_ work: WorkID) -> [WorkFile] {
        guard let detail = details[work] else {
            return []
        }
        let files = FileGroup.ordered(detail.files)
        let marks = Dictionary(notes.marks.filter { $0.work == work }.map { ($0.file, $0) }) { $1 }
        guard !marks.isEmpty else {
            return files
        }
        return files.map { file in
            guard let mark = marks[file.id], mark.contentID == file.contentID else {
                return file
            }
            var file = file
            file.mark = mark.isViewed ? .viewed : .notViewed
            return file
        }
    }

    /// Marks a file viewed, or not: here at once, and on the Mac when it's
    /// there.
    public func setViewed(_ isViewed: Bool, work: WorkID, file: FileID, contentID: String) {
        let mark = PendingMark(work: work, file: file, contentID: contentID, isViewed: isViewed)
        note { notes in
            notes.marks.removeAll { $0.work == work && $0.file == file }
            notes.marks.append(mark)
        }
        if status == .live {
            post(mark.message)
        }
    }

    // MARK: Diffs and commits

    /// A file's diff: the one kept for its content, else the Mac's.
    public func diff(_ work: WorkID, _ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff {
        if let kept = await cache.diff(work: work, file: file.id, contentID: file.contentID) {
            return kept
        }
        guard case .diff(let diff) = try await ask(.diff(work, file.id)) else {
            throw .failed
        }
        save { await $0.save(diff, work: work) }
        return diff
    }

    /// A commit's files. A commit never changes, so one that's kept is it.
    public func commit(_ work: WorkID, sha: String) async throws(LinkRequestFailure) -> CommitDetail {
        if let kept = await cache.commit(work: work, sha: sha) {
            return kept
        }
        guard case .commit(let commit, let files) = try await ask(.commit(work, sha: sha)) else {
            throw .failed
        }
        let detail = CommitDetail(commit: commit, files: files)
        save { await $0.save(detail, work: work) }
        return detail
    }

    public func commitDiff(_ work: WorkID, sha: String, _ file: WorkFile) async throws(LinkRequestFailure) -> FileDiff {
        if let kept = await cache.commitDiff(work: work, sha: sha, file: file.id) {
            return kept
        }
        guard case .diff(let diff) = try await ask(.commitDiff(work, sha: sha, file.id)) else {
            throw .failed
        }
        save { await $0.save(diff, work: work, sha: sha) }
        return diff
    }

    // MARK: Asking

    /// Asks the Mac, twice if the first gets no answer in time. The same
    /// question asked while one is out waits for its answer.
    func ask(_ request: PhoneRequest) async throws(LinkRequestFailure) -> LinkReply {
        let key = Self.key(request)
        let task = asking[key] ?? Task {
            defer { asking[key] = nil }
            do {
                return try await askOnce(request)
            } catch LinkRequestFailure.timedOut {
                return try await askOnce(request)
            }
        }
        asking[key] = task
        do {
            let reply = try await task.value
            if case .failed(let failure) = reply {
                throw failure == .notFound ? LinkRequestFailure.notFound : .failed
            }
            return reply
        } catch let failure as LinkRequestFailure {
            throw failure
        } catch {
            throw .failed
        }
    }

    private func askOnce(_ request: PhoneRequest) async throws -> LinkReply {
        guard connection != nil, hasReachedMac, status == .live else {
            throw LinkRequestFailure.notConnected
        }
        let id = LinkRequestID()
        let timeout = Task {
            try? await services.sleep(Self.replyTimeout)
            if !Task.isCancelled {
                replies.removeValue(forKey: id)?.resume(throwing: LinkRequestFailure.timedOut)
            }
        }
        defer { timeout.cancel() }
        return try await withCheckedThrowingContinuation { continuation in
            replies[id] = continuation
            post(.request(id, request))
        }
    }

    private func failRequests() {
        let waiting = replies.values
        replies = [:]
        for continuation in waiting {
            continuation.resume(throwing: LinkRequestFailure.notConnected)
        }
    }

    private static func key(_ request: PhoneRequest) -> String {
        switch request {
        case .work(let work): "work \(work.rawValue)"
        case .diff(let work, let file): "diff \(work.rawValue) \(file.rawValue)"
        case .commit(let work, let sha): "commit \(work.rawValue) \(sha)"
        case .commitDiff(let work, let sha, let file): "commitDiff \(work.rawValue) \(sha) \(file.rawValue)"
        }
    }

    /// Sends a message after those before it: frames go in the order
    /// they're made.
    private func post(_ message: PhoneMessage) {
        guard let connection else {
            return
        }
        let before = sending
        sending = Task {
            await before?.value
            do {
                for frame in try await codec.frames(for: message) {
                    try await connection.send(frame)
                }
            } catch {
                logger.info("Couldn't send: \(String(describing: error), privacy: .public)")
                if case .request(let id, _) = message {
                    replies.removeValue(forKey: id)?.resume(throwing: LinkRequestFailure.notConnected)
                }
            }
        }
    }

    // MARK: Pushes

    /// Gives the relay the push tokens there are.
    func registerPushTokens() async {
        guard isRelayReady, let connection else {
            return
        }
        for token in pushTokens() {
            do {
                try await connection.register(token)
            } catch {
                logger.info("Couldn't register a push token: \(String(describing: error), privacy: .public)")
            }
        }
    }

    /// Gives them over a connection of its own, while the app is in the
    /// background.
    func registerPushTokensAway() async {
        guard connection == nil else {
            return await registerPushTokens()
        }
        let connection = services.connect(RelayEndpoint(pairing, side: .phone))
        _ = await services.bounded(connection, .seconds(20)) {
            await connection.start()
            for await event in connection.events {
                switch event {
                case .connected:
                    for token in pushTokens() {
                        try? await connection.register(token)
                    }
                    // What's sent just before a connection stops can be lost.
                    try? await services.sleep(.seconds(2))
                    return true
                case .refused:
                    return false
                default:
                    break
                }
            }
            return false
        }
    }

    // MARK: Ending

    /// The pairing ended: takes nothing more from the Mac, and deletes
    /// everything it sent, here and on disk.
    func erase() async {
        hasEnded = true
        onEnd = {}
        onBoardChange = {}
        failRequests()
        board = nil
        details = [:]
        notes = PhoneNotes()
        await cache.close()
    }

    /// Tells the Mac this iPhone is unpaired and closes the channel, over
    /// the connection there is. Returns whether it's closed; it isn't when
    /// there's no connection, or the relay takes too long.
    func sayGoodbye() async -> Bool {
        defer { disconnect() }
        guard isRelayReady, let connection else {
            return false
        }
        return await services.bounded(connection, ChannelCloser.timeout) {
            await sending?.value
            for frame in (try? await codec.frames(for: .unpaired)) ?? [] {
                try? await connection.send(frame)
            }
            return (try? await connection.closeChannel()) != nil
        }
    }

    // MARK: Keeping

    /// Changes the iPhone's own notes, and keeps them.
    private func note(_ change: (inout PhoneNotes) -> Void) {
        var changed = notes
        change(&changed)
        guard changed != notes else {
            return
        }
        notes = changed
        save { await $0.save(changed) }
    }

    /// Writes to the cache, in order.
    private func save(_ write: @escaping (LinkCache) async -> Void) {
        guard !hasEnded else {
            return
        }
        let before = saving
        saving = Task {
            await before?.value
            await write(cache)
        }
    }

    /// Waits for what's being written and sent, for tests.
    func settle() async {
        await sending?.value
        await saving?.value
    }
}

nonisolated extension PendingMark {
    var message: PhoneMessage {
        .setViewed(work: work, file: file, contentID: contentID, viewed: isViewed)
    }

    /// Whether the Mac's detail has the mark, or content it isn't about.
    func isSettled(by detail: WorkDetail) -> Bool {
        guard let theirs = detail.files.first(where: { $0.id == file }), theirs.contentID == contentID else {
            return true
        }
        return (theirs.mark == .viewed) == isViewed
    }
}
