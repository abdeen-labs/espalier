import EspalierLink
import EspalierSupport
import Foundation

/// Notifies the paired iPhones when work goes quiet or needs the user, and
/// keeps their Live Activity on what's changing now.
///
/// - Each thing is told once: when work that was changing stops with changes
///   left, when an operation stops in it, when its pull request's checks
///   fail or a review asks for changes. What was already so when Espalier
///   first saw the work isn't news.
/// - Nothing is told while the user is at the Mac using Espalier.
/// - The Live Activity starts when something starts changing, updates at
///   most every `activityInterval` (Apple budgets them), and ends when
///   nothing is.
@MainActor
final class PhoneNotifier {
    static let activityInterval: Duration = .seconds(20)
    /// The longest a Live Activity's start waits for its work's line counts,
    /// which load once the work is known to be changing.
    static let countsWait: Duration = .seconds(5)
    /// How long after the user last touched the Mac they've left it, even
    /// with Espalier still in front.
    private static let absence: TimeInterval = 5 * 60
    /// The most characters of a name in a push, which has to be small.
    private static let nameLimit = 60

    private weak var app: AppModel?
    private let environment: AppEnvironment
    private let scheduler: any Scheduler
    var links: @MainActor () -> [PhoneLink] = { [] }

    private var known: [WorkID: Known] = [:]
    private var activities: [ChannelID: Activity] = [:]
    /// What the Live Activity would show now, without its time; nil while
    /// nothing is changing.
    private var content: ActivityContent?
    private var activityTimer: Task<Void, Never>?

    /// How a piece of work was at the last update.
    private struct Known {
        var isChanging: Bool
        var operation: RepositoryIndicator.StoppedOperation?
        /// The branch HEAD was last on: a rebase detaches it.
        var branch: String?
        /// The pull request whose checks are failing, and the one a review
        /// asked for changes to.
        var failedChecks: Int?
        var requestedChanges: Int?

        init(_ piece: PieceOfWork, previous: Self?) {
            isChanging = if case .inProgress(.changingNow) = piece.phase { true } else { false }
            operation = piece.stoppedOperation
            branch = if case .branch(let name)? = piece.head { name } else { previous?.branch }
            if case .open(let pullRequest)? = piece.pullRequest {
                failedChecks = pullRequest.checks == .failing ? pullRequest.number : nil
                requestedChanges = pullRequest.review == .changesRequested ? pullRequest.number : nil
            } else if piece.pullRequest == nil || piece.pullRequest == .unknown {
                // Not known for now, as while a rebase has the branch detached.
                failedChecks = previous?.failedChecks
                requestedChanges = previous?.requestedChanges
            }
        }
    }

    /// An iPhone's Live Activity.
    private struct Activity {
        /// Whether it was started since something started changing: one the
        /// user dismissed stays away until the next time.
        var hasStarted = false
        /// When its start began to wait for line counts.
        var waitingSince: Date?
        var hasEnded = false
        var sent: ActivityContent?
        var sentAt: Date?
    }

    init(app: AppModel, environment: AppEnvironment) {
        self.app = app
        self.environment = environment
        scheduler = environment.scheduler
    }

    func stop() {
        known = [:]
        activities = [:]
        content = nil
        activityTimer?.cancel()
        activityTimer = nil
    }

    // MARK: Notifications

    func update(_ work: [PieceOfWork], _ details: [WorkID: WorkDetail]) {
        guard let app else {
            return
        }
        let isUserPresent = app.isActive && environment.phone.timeSinceInput() < Self.absence
        var seen: Set<WorkID> = []
        for piece in work where piece.hasStatus {
            let id = phoneWorkID(piece.id)
            seen.insert(id)
            let previous = known[id]
            let now = Known(piece, previous: previous)
            known[id] = now
            guard let previous, !isUserPresent else {
                continue
            }
            for news in news(of: piece, from: previous, to: now, details[id]) {
                for link in links() {
                    link.alert(
                        AlertContent(title: news.title, body: news.body, work: id),
                        collapse: link.pairing.opaqueName("\(news.kind)-\(id.rawValue)")
                    )
                }
            }
        }
        known = known.filter { seen.contains($0.key) }

        let changing = app.board(of: work).inProgress.filter { piece in
            if case .inProgress(.changingNow) = piece.phase { true } else { false }
        }
        content = changing.isEmpty ? nil : ActivityContent(
            asOf: .distantPast,
            macName: Self.shortened(environment.phone.macName()),
            changingCount: changing.count,
            rows: changing.prefix(ActivityContent.rowLimit).map { piece in
                let id = phoneWorkID(piece.id)
                var head = WorkHead(piece.head, presentation: environment.phone.presentation)
                if let name = head?.name {
                    head?.name = Self.shortened(name)
                }
                return ActivityContent.Row(
                    id: id,
                    title: Self.shortened(piece.title),
                    head: head,
                    changes: details[id]?.counts
                )
            }
        )
        updateActivities()
    }

    private struct News {
        /// Notifications of one kind about one piece of work replace each
        /// other.
        var kind: String
        var title: String
        var body: String
    }

    private func news(of piece: PieceOfWork, from previous: Known, to now: Known, _ detail: WorkDetail?) -> [News] {
        guard let preferences = app?.preferences else {
            return []
        }
        var news: [News] = []
        let title = Self.shortened(piece.title)
        if preferences.notifiesPhoneWhenQuiet, previous.isChanging, !now.isChanging, now.operation == nil, piece.changedFilesCount > 0,
           !PieceOfWork.isChangingNow(lastChanged: piece.lastChanged, at: scheduler.now) {
            news.append(News(kind: "quiet", title: "No recent changes in \(title)", body: Self.quietBody(piece, detail)))
        }
        guard preferences.notifiesPhoneWhenNeeded else {
            return news
        }
        let reasons = preferences.needsYouReasons
        if let operation = now.operation, previous.operation != operation, reasons.contains(.stoppedOperation) {
            news.append(News(
                kind: "stopped",
                title: "\(title) needs you",
                body: Self.stoppedBody(operation, branch: now.branch, conflictedFiles: piece.conflictedFilesCount)
            ))
        }
        if case .open(let pullRequest)? = piece.pullRequest, reasons.contains(.pullRequestAttention) {
            if let failed = now.failedChecks, failed != previous.failedChecks {
                news.append(News(kind: "checks", title: "\(title) needs you", body: "Checks failed on #\(pullRequest.number)\(Self.on(now.branch))."))
            }
            if let requested = now.requestedChanges, requested != previous.requestedChanges {
                news.append(News(kind: "review", title: "\(title) needs you", body: "Changes requested on #\(pullRequest.number)\(Self.on(now.branch))."))
            }
        }
        return news
    }

    /// "agent/nav: 9 files changed (+204 −37)."
    private static func quietBody(_ piece: PieceOfWork, _ detail: WorkDetail?) -> String {
        let prefix = switch piece.head {
        case .branch(let name)?, .unborn(let name)?: "\(shortened(name)): "
        case .detached?, nil: ""
        }
        guard let counts = detail?.counts, counts.files > 0 else {
            return "\(prefix)\(files(piece.changedFilesCount)) changed."
        }
        return "\(prefix)\(files(counts.files)) changed (+\(counts.additions.formatted()) \u{2212}\(counts.deletions.formatted()))."
    }

    /// "Rebase of agent/onboarding stopped with 2 conflicted files."
    private static func stoppedBody(_ operation: RepositoryIndicator.StoppedOperation, branch: String?, conflictedFiles: Int) -> String {
        let (name, preposition) = switch operation {
        case .rebase: ("Rebase", "of")
        case .merge: ("Merge", "into")
        case .cherryPick: ("Cherry-pick", "onto")
        case .revert: ("Revert", "on")
        }
        let place = branch.map { " \(preposition) \(shortened($0))" } ?? ""
        let conflicts = switch conflictedFiles {
        case 0: "."
        case 1: " with 1 conflicted file."
        default: " with \(conflictedFiles.formatted()) conflicted files."
        }
        return "\(name)\(place) stopped\(conflicts)"
    }

    private static func on(_ branch: String?) -> String {
        branch.map { " (\(shortened($0)))" } ?? ""
    }

    private static func files(_ count: Int) -> String {
        count == 1 ? "1 file" : "\(count.formatted()) files"
    }

    private static func shortened(_ name: String) -> String {
        name.count <= nameLimit ? name : name.prefix(nameLimit - 1) + "\u{2026}"
    }

    // MARK: The Live Activity

    /// Starts, updates, or ends each iPhone's Live Activity, as what's
    /// changing, the setting, and what the relay can push call for.
    func updateActivities() {
        let content = app?.preferences.showsPhoneLiveActivity == true ? content : nil
        let now = scheduler.now
        var wait: Duration?
        for link in links() where link.connection == .connected {
            var activity = activities[link.pairing.id] ?? Activity()
            defer { activities[link.pairing.id] = activity }
            // The iPhone has a token for the one that's running.
            let isRunning = link.pushKinds.contains(.activity)
            guard let content else {
                if isRunning, !activity.hasEnded {
                    end(link)
                    activity = Activity(hasEnded: true)
                } else if !isRunning {
                    activity = Activity()
                }
                continue
            }
            var dated = content
            dated.asOf = now
            if isRunning {
                activity.hasStarted = true
                activity.hasEnded = false
                guard activity.sent != content else {
                    continue
                }
                if let sentAt = activity.sentAt, case let due = Self.activityInterval - .seconds(now.timeIntervalSince(sentAt)), due > .zero {
                    wait = min(wait ?? due, due)
                    continue
                }
                link.updateActivity(.update, dated)
            } else if link.pushKinds.contains(.activityStart), !activity.hasStarted {
                if content.rows.contains(where: { $0.changes == nil }) {
                    let since = activity.waitingSince ?? now
                    activity.waitingSince = since
                    let due = Self.countsWait - .seconds(now.timeIntervalSince(since))
                    if due > .zero {
                        wait = min(wait ?? due, due)
                        continue
                    }
                }
                activity.hasStarted = true
                link.updateActivity(.start, dated)
            } else {
                continue
            }
            activity.sent = content
            activity.sentAt = now
        }

        activityTimer?.cancel()
        activityTimer = wait.map { wait in
            Task { [weak self, scheduler] in
                try? await scheduler.sleep(for: wait)
                if !Task.isCancelled {
                    self?.updateActivities()
                }
            }
        }
    }

    /// Ends every Live Activity: the Mac is going away, and what they say
    /// stops being so. They start again when it's back.
    func endActivities() {
        activityTimer?.cancel()
        activityTimer = nil
        for link in links() where link.connection == .connected && link.pushKinds.contains(.activity) {
            end(link)
        }
        activities = [:]
    }

    private func end(_ link: PhoneLink) {
        let name = Self.shortened(environment.phone.macName())
        link.updateActivity(.end, ActivityContent(asOf: scheduler.now, macName: name, changingCount: 0, rows: []))
    }
}
