import EspalierLink
import EspalierSupport
import Foundation
import GitKit
import Observation
import os

private let logger = Log.logger(category: "phone")

/// What the paired iPhones see of the Mac's work, kept current.
///
/// - **The board** follows the app's own (`AppModel.board(of:)`): a change
///   updates it at once, and the ones after it at most every
///   `updateInterval`.
/// - **Details** (`loadWork`) load for the work on the board, the work on an
///   iPhone's screen first, and again only for a worktree that changed. They
///   load one at a time, taking turns with the statuses in the background.
/// - An iPhone whose app is open gets the board, and the detail of the work
///   on its screen, whenever they change.
/// - For one that isn't there, the relay keeps **a snapshot**: at most one
///   every `snapshotInterval`, when something changed. Diffs are kept by
///   their file's content, so only the files that changed are made again.
///
/// Everything here only reads repositories. What an iPhone names (work,
/// files, commits) is looked up among what was listed; nothing it sends
/// becomes a path or an argument to git.
@MainActor
final class PhoneFeed {
    static let updateInterval: Duration = .milliseconds(1500)
    static let snapshotInterval: Duration = .seconds(60)
    /// How old a detail an iPhone asks for can be before it loads again.
    private static let freshness: TimeInterval = 10
    /// The most bytes one diff takes of a snapshot.
    private static let snapshotDiffLimit = 512 * 1024

    private weak var app: AppModel?
    private let environment: AppEnvironment
    private let scheduler: any Scheduler
    /// The iPhones' connections.
    var links: @MainActor () -> [PhoneLink] = { [] }
    /// Called with the pieces of work and their details at each update.
    var onUpdate: (@MainActor ([PieceOfWork], [WorkID: WorkDetail]) -> Void)?

    private(set) var isRunning = false
    /// Bumped by `start()` and `stop()`, so what's left of an earlier run
    /// does nothing.
    private var generation: UInt64 = 0
    /// Bumped whenever a snapshot would differ.
    private(set) var revision: UInt64 = 0

    private var pieces: [WorkID: PieceOfWork] = [:]
    /// The work on the board, in its order.
    private var boardOrder: [WorkID] = []
    private var workBoard: WorkBoard?
    /// The board as last made, without its time.
    private var board: Board?
    private var lastDate = Date.distantPast
    private var entries: [WorkID: Entry] = [:]
    private var marksRevision: UInt64 = 0

    private var lastUpdate: Date?
    private var updateTimer: Task<Void, Never>?
    /// The work whose details are to load, in order.
    private var queue: [WorkID] = []
    private var loading: Task<Void, Never>?
    private var loads: [WorkID: Task<Void, Never>] = [:]
    private var lastSnapshot: Date?
    private var snapshotTimer: Task<Void, Never>?
    /// Making and sending the snapshots, once their time has come.
    private var snapshotMaking: Task<Void, Never>?
    private var requests: [UUID: Task<Void, Never>] = [:]
    /// One mark at a time, in the order they came.
    private let markTurns = SerialTurns()

    /// What's kept of a piece of work.
    private struct Entry {
        /// What it was loaded for; nil until it has loaded.
        var signature: Signature?
        var loadedAt: Date?
        var loaded: LoadedWork?
        var failure: LinkFailure?
        /// The detail, with the viewed marks as they are, without its time.
        var detail: WorkDetail?
        var diffs: [FileID: CachedDiff] = [:]
        var commitFiles: [String: [LoadedWork.File]] = [:]
    }

    /// What tells that a worktree changed.
    private struct Signature: Equatable {
        var status: WorktreeStatusSnapshot?
        var tip: String?
        /// The commit its base is at, where it's known.
        var baseTip: String?
    }

    private struct CachedDiff {
        let changeID: String
        let comparedWith: String
        let diff: FileDiff
        /// About how much of a snapshot it takes.
        let size: Int
    }

    init(app: AppModel, environment: AppEnvironment) {
        self.app = app
        self.environment = environment
        scheduler = environment.scheduler
    }

    // MARK: Running

    func start() {
        guard !isRunning else {
            return
        }
        isRunning = true
        generation &+= 1
        setNeedsUpdate()
    }

    /// Stops, and forgets everything.
    func stop() {
        isRunning = false
        generation &+= 1
        updateTimer?.cancel()
        updateTimer = nil
        cancelSnapshots()
        loading?.cancel()
        loading = nil
        for task in requests.values {
            task.cancel()
        }
        requests = [:]
        loads = [:]
        queue = []
        pieces = [:]
        boardOrder = []
        workBoard = nil
        board = nil
        entries = [:]
        lastUpdate = nil
        lastSnapshot = nil
    }

    /// Updates soon: at once when the last update was a while ago.
    func setNeedsUpdate() {
        guard isRunning, updateTimer == nil else {
            return
        }
        let sinceLast = lastUpdate.map { Duration.seconds(scheduler.now.timeIntervalSince($0)) } ?? Self.updateInterval
        let wait = min(max(Self.updateInterval - sinceLast, .zero), Self.updateInterval)
        let generation = generation
        updateTimer = Task { [weak self, scheduler] in
            try? await scheduler.sleep(for: wait)
            guard let self, self.generation == generation else {
                return
            }
            self.updateTimer = nil
            self.update()
        }
    }

    /// Reads the work as it is, sends what changed, and loads what's out of
    /// date.
    private func update() {
        guard isRunning, let app else {
            return
        }
        lastUpdate = scheduler.now
        let generation = generation
        let (work, workBoard, marks) = withObservationTracking {
            let work = app.piecesOfWork
            return (work, app.board(of: work), app.viewedMarks.changes)
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self, self.generation == generation else {
                    return
                }
                self.setNeedsUpdate()
            }
        }
        pieces = Dictionary(work.map { (phoneWorkID($0.id), $0) }, uniquingKeysWith: { first, _ in first })
        self.workBoard = workBoard
        boardOrder = (workBoard.needsYou + workBoard.inProgress).map { phoneWorkID($0.id) }
        entries = entries.filter { pieces[$0.key] != nil }
        if marks != marksRevision {
            marksRevision = marks
            for id in entries.keys {
                updateDetail(id)
            }
        }
        publish()
        onUpdate?(work, details)

        queue = []
        for id in links().compactMap(\.focused) + boardOrder where !queue.contains(id) && isOutOfDate(id) {
            queue.append(id)
        }
        loadQueued()
    }

    /// The details loaded so far.
    private var details: [WorkID: WorkDetail] {
        entries.compactMapValues(\.detail)
    }

    /// The time now, or the last one used if the clock went back since: a
    /// board never looks older than the one before it.
    private func date() -> Date {
        lastDate = max(lastDate, scheduler.now)
        return lastDate
    }

    // MARK: Sending

    /// Makes the board, and sends it and the details to the iPhones that
    /// show them, where they changed.
    private func publish() {
        guard let workBoard else {
            return
        }
        let board = Board(workBoard, asOf: .distantPast, details: details, presentation: environment.phone.presentation)
        if board != self.board {
            self.board = board
            revision &+= 1
        }
        for link in links() {
            send(to: link)
        }
        scheduleSnapshot()
    }

    /// Sends an iPhone whose app is open what it doesn't have yet.
    private func send(to link: PhoneLink) {
        guard link.isWatching, let board else {
            return
        }
        if link.sentBoard != board {
            link.sentBoard = board
            link.send(.board(board.made(at: date())))
        }
        if let focused = link.focused, let detail = entries[focused]?.detail, link.sentWork[focused] != detail {
            link.sentWork[focused] = detail
            link.send(.work(detail.made(at: date())))
        }
    }

    /// A connection came, went, or was asked something: sends what the
    /// iPhone doesn't have.
    func linkDidChange(_ link: PhoneLink) {
        guard isRunning else {
            return
        }
        if board == nil {
            setNeedsUpdate()
        }
        send(to: link)
        scheduleSnapshot()
    }

    /// The iPhone shows other work: loads it before the rest.
    func focusDidChange(_ link: PhoneLink) {
        guard isRunning, let id = link.focused, pieces[id] != nil else {
            return
        }
        send(to: link)
        if isOutOfDate(id) {
            startRequest { await self.load(id) }
        }
    }

    // MARK: Loading details

    private func signature(_ id: WorkID, baseRef: String?) -> Signature? {
        guard let app, let piece = pieces[id] else {
            return nil
        }
        return Signature(
            status: app.worktreeActivity.snapshots[piece.id],
            tip: piece.tip,
            baseTip: baseRef.flatMap { tip(of: $0, in: piece.record.id) }
        )
    }

    /// The commit a branch is at, as a worktree that has it checked out or
    /// the repository's model tells.
    private func tip(of ref: String, in repository: RepositoryID) -> String? {
        for piece in pieces.values where piece.record.id == repository {
            if case .branch(let name)? = piece.head, JSCompat.strictEquals("refs/heads/\(name)", ref) {
                return piece.tip
            }
        }
        return app?.models[repository]?.gitState.branches.all.first { JSCompat.strictEquals($0.ref, ref) }?.tip.sha
    }

    private func isOutOfDate(_ id: WorkID) -> Bool {
        guard let entry = entries[id], let loadedFor = entry.signature else {
            return pieces[id]?.hasStatus == true
        }
        return signature(id, baseRef: entry.loaded?.baseRef) != loadedFor
    }

    private func loadQueued() {
        guard loading == nil, !queue.isEmpty, let turns = app?.background.indicatorWatcher.turns else {
            return
        }
        let generation = generation
        loading = Task { [weak self] in
            while let self, self.generation == generation, !self.queue.isEmpty {
                let id = self.queue.removeFirst()
                await turns.run { await self.load(id) }
            }
            guard let self, self.generation == generation else {
                return
            }
            self.loading = nil
        }
    }

    /// Loads a piece of work's detail; one already loading is waited for.
    private func load(_ id: WorkID) async {
        if let running = loads[id] {
            await running.value
            return
        }
        let generation = generation
        let task = Task { await loadNow(id) }
        loads[id] = task
        await task.value
        if self.generation == generation {
            loads[id] = nil
        }
    }

    private func loadNow(_ id: WorkID) async {
        guard let app, let piece = pieces[id], var signature = signature(id, baseRef: nil) else {
            return
        }
        let generation = generation
        let request = PhoneWorkRequest(
            path: piece.path,
            record: piece.record,
            remoteNames: app.models[piece.record.id]?.gitState.remotes.all.map(\.name) ?? []
        )
        let environment = environment
        var loaded: LoadedWork?
        var failure: LinkFailure?
        do {
            loaded = try await environment.withRuntimes { try await loadWork(request) }
            failure = loaded == nil ? .notFound : nil
        } catch {
            logger.error("Could not load a worktree's work: \(error.localizedDescription, privacy: .public)")
            failure = .failed
        }
        guard self.generation == generation, pieces[id] != nil, !Task.isCancelled else {
            return
        }
        signature.baseTip = self.signature(id, baseRef: loaded?.baseRef)?.baseTip
        var entry = entries[id] ?? Entry()
        entry.signature = signature
        entry.loadedAt = scheduler.now
        entry.failure = failure
        if failure != .failed {
            // Git failing says nothing of the work: what there was stays.
            entry.loaded = loaded
        }
        if let loaded {
            entry.diffs = entry.diffs.filter { id, cached in
                loaded.file(id).map { isCurrent(cached, $0, loaded) } ?? false
            }
            let commits = Set(loaded.commits.map(\.sha))
            entry.commitFiles = entry.commitFiles.filter { commits.contains($0.key) }
        }
        entries[id] = entry
        updateDetail(id)
        for link in links() where link.focused == id {
            send(to: link)
        }
    }

    /// Makes a loaded piece of work's detail again, with the marks as they
    /// are.
    private func updateDetail(_ id: WorkID) {
        guard let entry = entries[id], let piece = pieces[id] else {
            return
        }
        let marks = app?.viewedMarks.marks(for: piece.path) ?? [:]
        let detail = entry.loaded.map { WorkDetail(id: id, $0, marks: marks) }
        guard detail != entry.detail else {
            return
        }
        entries[id]?.detail = detail
        revision &+= 1
        setNeedsUpdate()
    }

    // MARK: Diffs

    private func isCurrent(_ cached: CachedDiff, _ file: LoadedWork.File, _ work: LoadedWork) -> Bool {
        JSCompat.strictEquals(cached.changeID, file.change.id) && cached.diff.contentID == file.summary.contentID
            && cached.comparedWith == work.comparedWith
    }

    /// A file's diff from what the work is compared with to the working
    /// tree.
    private func diff(_ id: WorkID, _ file: LoadedWork.File, in work: LoadedWork) async throws -> CachedDiff {
        if let cached = entries[id]?.diffs[file.summary.id], isCurrent(cached, file, work) {
            return cached
        }
        let presentation = environment.phone.presentation
        let environment = environment
        let diff = try await environment.withRuntimes {
            try await loadPhoneDiff(work.repository, file.change, .workingTree(since: work.comparedWith), presentation: presentation)
        }
        let cached = CachedDiff(changeID: file.change.id, comparedWith: work.comparedWith, diff: diff, size: await packedSize(of: diff))
        // The file may have changed, or gone, while it loaded.
        if let now = entries[id]?.loaded, let file = now.file(file.summary.id), isCurrent(cached, file, now) {
            entries[id]?.diffs[file.summary.id] = cached
        }
        return cached
    }

    // MARK: What an iPhone asks

    /// Answers an iPhone, in its own time.
    func answer(_ request: PhoneRequest, _ id: LinkRequestID, for link: PhoneLink) {
        guard isRunning else {
            link.send(.reply(id, .failed(.failed)))
            return
        }
        startRequest { [weak link] in
            let reply = await self.reply(to: request)
            guard !Task.isCancelled else {
                return
            }
            link?.send(.reply(id, reply))
        }
    }

    private func startRequest(_ body: @escaping @MainActor () async -> Void) {
        let id = UUID()
        requests[id] = Task { [weak self] in
            await body()
            self?.requests[id] = nil
        }
    }

    private func reply(to request: PhoneRequest) async -> LinkReply {
        do {
            switch request {
            case .work(let id):
                try await loadIfNeeded(id, atMostOld: Self.freshness)
                guard let detail = entries[id]?.detail else {
                    throw LinkFailure.notFound
                }
                return .work(detail.made(at: date()))
            case .diff(let id, let fileID):
                let work = try await work(id)
                guard let file = work.file(fileID) else {
                    throw LinkFailure.notFound
                }
                return .diff(try await diff(id, file, in: work).diff)
            case .commit(let id, let sha):
                let work = try await work(id)
                let (commit, files) = try await commit(sha, of: id, work)
                return .commit(commit, files: files.map(\.summary))
            case .commitDiff(let id, let sha, let fileID):
                let work = try await work(id)
                let (commit, files) = try await commit(sha, of: id, work)
                guard let file = files.first(where: { $0.summary.id == fileID }) else {
                    throw LinkFailure.notFound
                }
                let presentation = environment.phone.presentation
                return .diff(try await environment.withRuntimes {
                    try await loadPhoneDiff(work.repository, file.change, .commit(sha: commit.sha), presentation: presentation)
                })
            }
        } catch let failure as LinkFailure {
            return .failed(failure)
        } catch {
            logger.error("Could not answer an iPhone: \(error.localizedDescription, privacy: .public)")
            return .failed(.failed)
        }
    }

    /// Loads a piece of work the Mac lists, unless what's loaded is
    /// current and no older than `age`.
    private func loadIfNeeded(_ id: WorkID, atMostOld age: TimeInterval?) async throws(LinkFailure) {
        if board == nil {
            update()
        }
        guard pieces[id] != nil else {
            throw .notFound
        }
        let isOld = age.map { age in
            entries[id]?.loadedAt.map { scheduler.now.timeIntervalSince($0) > age } ?? true
        } ?? false
        if entries[id]?.loaded == nil || isOld || (age != nil && isOutOfDate(id)) {
            await load(id)
        }
        if let failure = entries[id]?.failure {
            throw failure
        }
    }

    private func work(_ id: WorkID) async throws(LinkFailure) -> LoadedWork {
        try await loadIfNeeded(id, atMostOld: nil)
        guard let loaded = entries[id]?.loaded else {
            throw .notFound
        }
        return loaded
    }

    /// One of the work's listed commits, and its files.
    private func commit(_ sha: String, of id: WorkID, _ work: LoadedWork) async throws -> (CommitSummary, [LoadedWork.File]) {
        guard let commit = work.commits.first(where: { $0.sha == sha }) else {
            throw LinkFailure.notFound
        }
        if let files = entries[id]?.commitFiles[commit.sha] {
            return (commit, files)
        }
        let files = try await environment.withRuntimes { try await loadCommitFiles(work.repository, commit.sha) }
        entries[id]?.commitFiles[commit.sha] = files
        return (commit, files)
    }

    /// Marks a file viewed, or not, unless it has changed since the iPhone
    /// loaded it. The same as marking it on the Mac: it writes Espalier's
    /// marks, and an open All Work shows it.
    func setViewed(_ viewed: Bool, _ fileID: FileID, contentID: String, in id: WorkID) {
        guard isRunning else {
            return
        }
        startRequest {
            await self.markTurns.run {
                guard let work = try? await self.work(id), let file = work.file(fileID) else {
                    return
                }
                let path = ExactString(file.change.path)
                let current = try? await self.environment.withRuntimes { try await getContentIDs(work.repository, [file.change]) }
                guard let current, current[path] ?? deletedContentID == contentID, let app = self.app, let piece = self.pieces[id] else {
                    return
                }
                var marks = app.viewedMarks.marks(for: piece.path)
                marks[path] = viewed ? contentID : nil
                app.viewedMarks.setMarks(marks, for: piece.path)
                for model in app.models.values where JSCompat.strictEquals(model.record.path, piece.path) {
                    model.allWork.viewedMarksDidChange()
                }
            }
        }
    }

    // MARK: Snapshots

    private func needsSnapshot(_ link: PhoneLink) -> Bool {
        link.connection == .connected && !link.isWatching && link.snapshotRevision != revision
    }

    /// Leaves the relay a snapshot for the iPhones that aren't there, once
    /// the last one is `snapshotInterval` old.
    private func scheduleSnapshot() {
        guard isRunning, board != nil, snapshotTimer == nil, links().contains(where: needsSnapshot) else {
            return
        }
        let generation = generation
        let interval = Self.snapshotInterval
        let sinceLast = lastSnapshot.map { Duration.seconds(scheduler.now.timeIntervalSince($0)) } ?? interval
        let wait = min(max(interval - sinceLast, .zero), interval)
        snapshotTimer = Task { [weak self, scheduler] in
            try? await scheduler.sleep(for: wait)
            guard let self, self.generation == generation, !Task.isCancelled else {
                return
            }
            let making = Task { await self.makeSnapshots() }
            self.snapshotMaking = making
            await making.value
            guard self.generation == generation, !Task.isCancelled else {
                return
            }
            self.snapshotMaking = nil
            self.snapshotTimer = nil
            // What changed meanwhile goes into the next one. (These haven't
            // told that they were sent yet: it finds that out as it's due.)
            self.scheduleSnapshot()
        }
    }

    private func makeSnapshots() async {
        let generation = generation
        // What's loading belongs in it.
        await EspalierCore.wait(atMost: .seconds(20), scheduler) { await self.loading?.value }
        guard self.generation == generation, !Task.isCancelled, links().contains(where: needsSnapshot) else {
            return
        }
        let diffs = await snapshotDiffs { false }
        guard self.generation == generation, !Task.isCancelled else {
            return
        }
        lastSnapshot = scheduler.now
        for link in links() where needsSnapshot(link) {
            keepSnapshot(diffs, absence: nil, on: link)
        }
    }

    private func cancelSnapshots() {
        snapshotTimer?.cancel()
        snapshotTimer = nil
        snapshotMaking?.cancel()
        snapshotMaking = nil
    }

    private func keepSnapshot(_ diffs: [SnapshotDiff], absence: MacAbsence?, on link: PhoneLink) {
        guard let board else {
            return
        }
        let date = date()
        link.keep(
            LinkSnapshot(
                board: board.made(at: date),
                details: snapshotOrder.compactMap { entries[$0]?.detail?.made(at: date) },
                diffs: diffs,
                absence: absence
            ),
            revision: revision
        )
    }

    /// The board's work, what's most worth having first: what's changing
    /// now, then the latest changed.
    private var snapshotOrder: [WorkID] {
        func key(_ id: WorkID) -> (Bool, Date) {
            let piece = pieces[id]
            if case .inProgress(.changingNow)? = piece?.phase {
                return (true, piece?.lastChanged ?? .distantPast)
            }
            return (false, piece?.lastChanged ?? .distantPast)
        }
        return boardOrder.map { ($0, key($0)) }
            .sorted { x, y in
                x.1.0 != y.1.0 ? x.1.0 : x.1.1 > y.1.1
            }
            .map(\.0)
    }

    /// The diffs that fit a snapshot beside the details, the latest changed
    /// files of each piece of work first, making the ones that aren't kept
    /// until `isOver` says to stop.
    private func snapshotDiffs(until isOver: @MainActor () -> Bool) async -> [SnapshotDiff] {
        let order = snapshotOrder
        var room = RelayConnection.maximumSnapshotSize * 9 / 10
        room -= await packedSize(of: order.compactMap { entries[$0]?.detail })
        if let board {
            room -= await packedSize(of: board)
        }
        var diffs: [SnapshotDiff] = []
        for id in order {
            guard let work = entries[id]?.loaded else {
                continue
            }
            let files = work.files.sorted { ($0.summary.changedAt ?? .distantPast) > ($1.summary.changedAt ?? .distantPast) }
            for file in files {
                guard room > 0, isRunning, !Task.isCancelled else {
                    return diffs
                }
                var made = entries[id]?.diffs[file.summary.id].flatMap { isCurrent($0, file, work) ? $0 : nil }
                if made == nil, !isOver() {
                    let turns = app?.background.indicatorWatcher.turns
                    made = await turns?.run { try? await self.diff(id, file, in: work) } ?? nil
                }
                // One of newer content than the detail's comes with the next
                // detail.
                guard let made, made.diff.contentID == file.summary.contentID, made.size <= min(room, Self.snapshotDiffLimit) else {
                    continue
                }
                diffs.append(SnapshotDiff(work: id, diff: made.diff))
                room -= made.size
            }
        }
        return diffs
    }

    // MARK: Leaving and coming back

    /// The Mac is about to sleep, or Espalier to quit: tells the iPhones,
    /// and leaves each a last snapshot. It takes no longer than twice
    /// `limit`: so long to make the diffs that aren't kept, and so long to
    /// send.
    func leave(_ absence: MacAbsence, limit: Duration) async {
        guard isRunning else {
            return
        }
        cancelSnapshots()
        if board == nil {
            update()
        }
        for link in links() where link.isPhoneConnected {
            link.send(.leaving(absence))
        }
        var diffs: [SnapshotDiff] = []
        let end = scheduler.now.addingTimeInterval(limit / .seconds(1))
        await wait(atMost: limit, scheduler) {
            let made = await self.snapshotDiffs { self.scheduler.now >= end }
            if !Task.isCancelled {
                diffs = made
            }
        }
        if diffs.isEmpty {
            // Out of time: the ones already made.
            diffs = await snapshotDiffs { true }
        }
        for link in links() {
            keepSnapshot(diffs, absence: absence, on: link)
        }
        await wait(atMost: limit, scheduler) {
            for link in self.links() {
                await link.delivered()
            }
        }
    }

    /// The Mac woke: the snapshots at the relay say it's asleep.
    func cameBack() {
        for link in links() {
            link.snapshotRevision = nil
        }
        lastSnapshot = nil
        setNeedsUpdate()
        scheduleSnapshot()
    }

    // MARK: Waiting

    /// Waits until nothing loads and nothing asked for is unanswered; what
    /// waits for its time doesn't count (for tests).
    func idle() async {
        while true {
            if let loading {
                await loading.value
            } else if let request = requests.values.first {
                await request.value
            } else if let snapshotMaking {
                await snapshotMaking.value
                // Its timer's task takes over from it.
                await Task.yield()
            } else {
                return
            }
        }
    }
}

extension WorkDetail {
    /// The detail of loaded work, without its time.
    init(id: WorkID, _ work: LoadedWork, marks: [ExactString: String]) {
        self.init(
            id: id,
            asOf: .distantPast,
            baseName: work.baseName,
            commits: work.commits,
            commitCount: work.commitCount,
            files: work.files.map { file in
                var summary = file.summary
                summary.mark = switch marks[ExactString(file.change.path)] {
                case nil: .notViewed
                case summary.contentID?: .viewed
                case .some: .changedSince
                }
                return summary
            },
            hasUncommittedChanges: work.hasUncommittedChanges
        )
    }
}

/// About how many bytes `value` takes in a message: as JSON, compressed.
@concurrent
private func packedSize(of value: some Encodable & Sendable) async -> Int {
    guard let json = try? JSONEncoder().encode(value) as NSData, let packed = try? json.compressed(using: .zlib) else {
        return 0
    }
    return packed.length
}
