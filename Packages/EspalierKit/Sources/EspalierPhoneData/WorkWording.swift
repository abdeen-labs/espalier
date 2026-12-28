// What a card says of its work, in the Mac's words (EspalierUI's
// WorkWording), and the symbol beside it.

import EspalierLink
import Foundation

/// "1 file" or "14 files".
public func counted(_ count: Int, _ singular: String, _ plural: String? = nil) -> String {
    "\(count.formatted()) \(count == 1 ? singular : plural ?? singular + "s")"
}

/// The color a mark is in; the design gives each its shade.
public enum MarkTone: Sendable, Hashable {
    case accent, orange, plum, warning, failure, success, secondary, tertiary
}

extension WorkCard {
    /// How many files its changes are in: the branch's, else those not
    /// committed.
    public var fileCount: Int {
        changes?.files ?? uncommittedFileCount
    }

    /// The headline: "14 files", "Rebase stopped", "3 commits to push".
    public var headline: String {
        switch state {
        case .changingNow: counted(fileCount, "file")
        case .waitingOnChecks: "Waiting on checks"
        case .operationStopped(.rebase, _): "Rebase stopped"
        case .operationStopped(.merge, _): "Merge stopped"
        case .operationStopped(.cherryPick, _): "Cherry-pick stopped"
        case .operationStopped(.revert, _): "Revert stopped"
        case .checksFailing: "Checks failing"
        case .changesRequested: "Changes requested"
        case .filesChanged: counted(fileCount, "file") + " changed"
        case .commitsToPush(let count): counted(count, "commit") + " to push"
        case .merged: "Merged"
        case .commitsToPull(let count): counted(count, "commit") + " to pull"
        case .pushedWithoutPullRequest: "No pull request yet"
        }
    }

    /// What follows the headline, apart from a time: "2 conflicts", "on
    /// #142".
    public var detail: String? {
        switch state {
        case .operationStopped(_, let files): files == 0 ? nil : counted(files, "conflict")
        case .checksFailing(let number), .changesRequested(let number): "on #\(number)"
        case .waitingOnChecks(let number): "#\(number)"
        case .merged(let number, let base): "#\(number) into \(base)"
        case .changingNow, .filesChanged, .commitsToPush, .commitsToPull, .pushedWithoutPullRequest: nil
        }
    }

    /// Whether its files are the news, so it says when they changed and how
    /// much.
    public var isAboutFiles: Bool {
        switch state {
        case .changingNow, .filesChanged: true
        default: false
        }
    }

    /// The symbol beside the headline. Nothing's being written while the
    /// Mac is away.
    public func symbol(isAway: Bool) -> String {
        switch state {
        case .operationStopped: "exclamationmark.triangle"
        case .checksFailing: "xmark.circle"
        case .changesRequested: "text.bubble"
        case .filesChanged: "plus.forwardslash.minus"
        case .commitsToPush: "arrow.up"
        case .merged: "arrow.triangle.merge"
        case .commitsToPull: "arrow.down"
        case .pushedWithoutPullRequest: "arrow.triangle.pull"
        case .changingNow: isAway ? "plus.forwardslash.minus" : "pencil.and.scribble"
        case .waitingOnChecks: "clock"
        }
    }

    public func markTone(isAway: Bool) -> MarkTone {
        switch state {
        case .operationStopped: .warning
        case .checksFailing: .failure
        case .changesRequested: .plum
        case .filesChanged: .orange
        case .commitsToPush: .accent
        case .changingNow: isAway ? .orange : .accent
        case .merged: .success
        case .commitsToPull, .pushedWithoutPullRequest: .secondary
        case .waitingOnChecks: .tertiary
        }
    }
}

/// Times as a phone's rows say them.
public enum RelativeWording {
    /// "just now", "4 min ago", "3 hr ago", "yesterday", "Dec 24".
    public static func ago(_ date: Date, now: Date, calendar: Calendar = .current) -> String {
        let elapsed = now.timeIntervalSince(date)
        switch elapsed {
        case ..<60:
            return "just now"
        case ..<3600:
            return "\(Int(elapsed / 60)) min ago"
        default:
            if calendar.isDate(date, inSameDayAs: now) || elapsed < 6 * 3600 {
                return "\(Int(elapsed / 3600)) hr ago"
            }
            return day(date, now: now, calendar: calendar)
        }
    }

    /// The clock's time, for what doesn't move on while the Mac is away:
    /// "2:14 PM", "yesterday, 2:14 PM", "Dec 24, 2:14 PM".
    public static func at(_ date: Date, now: Date, calendar: Calendar = .current) -> String {
        let time = date.formatted(date: .omitted, time: .shortened)
        return calendar.isDate(date, inSameDayAs: now) ? time : "\(day(date, now: now, calendar: calendar)), \(time)"
    }

    /// `at`, after its preposition where it takes one: "at 2:14 PM",
    /// "yesterday, 2:14 PM".
    public static func when(_ date: Date, now: Date, calendar: Calendar = .current) -> String {
        let at = at(date, now: now, calendar: calendar)
        if calendar.isDate(date, inSameDayAs: now) {
            return "at \(at)"
        }
        return isYesterday(date, now: now, calendar: calendar) ? at : "on \(at)"
    }

    private static func day(_ date: Date, now: Date, calendar: Calendar) -> String {
        if isYesterday(date, now: now, calendar: calendar) {
            return "yesterday"
        }
        let isThisYear = calendar.isDate(date, equalTo: now, toGranularity: .year)
        return date.formatted(isThisYear ? .dateTime.month(.abbreviated).day() : .dateTime.month(.abbreviated).day().year())
    }

    private static func isYesterday(_ date: Date, now: Date, calendar: Calendar) -> Bool {
        calendar.date(byAdding: .day, value: -1, to: now).map { calendar.isDate(date, inSameDayAs: $0) } ?? false
    }
}
