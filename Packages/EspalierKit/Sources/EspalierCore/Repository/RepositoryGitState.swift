import EspalierSupport
import Foundation
import GitKit
import Observation

/// The repository's git state as the last refresh pass loaded it.
///
/// Only `RepositoryRefresher` writes it, and only when a value changed, so a
/// view reading one property isn't invalidated by a pass that changed
/// another (observable setters always notify).
@MainActor @Observable
public final class RepositoryGitState {
    /// HEAD: a branch, a detached commit, an unborn branch, or unknown.
    public internal(set) var tip: Tip = .unknown {
        didSet { branchesRevision = Self.nextBranchesRevision() }
    }
    /// How far the current branch is ahead of and behind its upstream.
    public internal(set) var aheadBehind: AheadBehind?
    /// The merge, rebase, cherry-pick, or revert in progress, if any.
    public internal(set) var inProgress: GitOperationInProgress?
    public internal(set) var branches = BranchesSnapshot() {
        didSet { branchesRevision = Self.nextBranchesRevision() }
    }
    public internal(set) var remotes = RemotesSnapshot() {
        didSet { branchesRevision = Self.nextBranchesRevision() }
    }
    /// A number that changes whenever `tip`, `branches`, or `remotes` is
    /// assigned, and that no repository's state had before: what was made
    /// from them is still right while the number is the same.
    @ObservationIgnored public private(set) var branchesRevision = RepositoryGitState.nextBranchesRevision()

    private static var lastBranchesRevision: UInt64 = 0

    private static func nextBranchesRevision() -> UInt64 {
        lastBranchesRevision += 1
        return lastBranchesRevision
    }
    /// Tag name to the SHA of the commit it points at; nil before the first
    /// load.
    public internal(set) var tags: [String: String]?
    public internal(set) var stashes = StashSnapshot()
    public internal(set) var worktrees: [WorktreeEntry] = []
    /// The identity git commits as (`git var GIT_AUTHOR_IDENT`).
    public internal(set) var commitAuthor: CommitIdentity?
    /// When the repository was last fetched (`FETCH_HEAD`'s modification
    /// date), if ever.
    public internal(set) var lastFetched: Date?
    /// The current branch's commits that aren't on its upstream (or on any
    /// remote), newest first, at most 100.
    public internal(set) var localCommitSHAs: [String] = []
    /// The tip `localCommitSHAs` and the branches were loaded for; a status
    /// showing another tip loads them again.
    @ObservationIgnored var refsTip: RefsTip?
    /// Counts the changes the features were told about (a pass's status,
    /// then its other steps), so features can tell a new snapshot.
    public internal(set) var generation: UInt64 = 0
    /// What the passes have loaded since the state was last reset (a new
    /// model, or a new path): a scope is here once a pass's steps for it
    /// have landed. A repository only the sidebar's status indicator
    /// refreshed hasn't loaded its remotes yet.
    public internal(set) var loaded: RefreshScope = []

    /// Whether the current branch is published: its upstream's
    /// remote-tracking branch exists, the only case status reports how far
    /// the branch is ahead and behind. A branch whose upstream is gone (a
    /// merged pull request's, deleted and pruned) isn't: the sync button
    /// offers to publish it, and the menu's Pull and GitHub branch items are
    /// off.
    public var isCurrentBranchPublished: Bool {
        tip.branch != nil && aheadBehind != nil
    }

    /// Whether the status, remotes, and refs have all loaded since the
    /// last reset. Before then, the remotes and the branch's upstream
    /// aren't known: a repository without them reads as one to publish.
    public var hasLoadedRemoteState: Bool {
        loaded.isSuperset(of: [.status, .remotes, .refs])
    }

    init() {}
}

/// The branches of a repository.
public struct BranchesSnapshot: Sendable, Equatable {
    /// Local branches and the remote branches no local branch tracks
    /// (`mergeRemoteAndLocalBranches`).
    public var all: [Branch] = []
    /// The default branch (`findDefaultBranch`): a local branch, or a
    /// remote branch, which `all` leaves out when a local branch of another
    /// name tracks it.
    public var defaultBranch: Branch?
    /// The parent's default branch, for forks contributing to it.
    public var upstreamDefaultBranch: Branch?
    /// The most recently checked out branches, at most five, without the
    /// default branch.
    public var recent: [Branch] = []
    /// `pull.rebase`: true or false, nil when unset or unrecognized.
    public var pullWithRebase: Bool?
    /// Each local branch's upstream, by the local branch's ref, when the
    /// upstream is a branch of the same listing (a remote-tracking branch,
    /// or a local branch for `branch.<name>.remote = .`): its full ref and
    /// tip. The upstream states key their cache by the two tips
    /// (BranchUpstreamStates.swift).
    public var upstreams: [ExactString: Branch]

    public init(
        all: [Branch] = [],
        defaultBranch: Branch? = nil,
        upstreamDefaultBranch: Branch? = nil,
        recent: [Branch] = [],
        pullWithRebase: Bool? = nil,
        upstreams: [ExactString: Branch] = [:]
    ) {
        self.all = all
        self.defaultBranch = defaultBranch
        self.upstreamDefaultBranch = upstreamDefaultBranch
        self.recent = recent
        self.pullWithRebase = pullWithRebase
        self.upstreams = upstreams
    }
}

/// The remotes of a repository.
public struct RemotesSnapshot: Sendable, Equatable {
    public var all: [Remote] = []
    /// `origin`, or else the first remote (`findDefaultRemote`).
    public var defaultRemote: Remote?
    /// The current branch's upstream remote if it exists, else the default.
    public var currentRemote: Remote?
    /// The remote pointing at a fork's parent (`findUpstreamRemote`).
    public var upstreamRemote: Remote?
    /// The names of the fork remotes Espalier added, which the repository's
    /// configuration marks (`getForkRemoteNames`): their branches are hidden
    /// and they're pruned once unused. Empty when the marks can't be read.
    public var forkRemoteNames: Set<ExactString>
    /// The names of the remotes marked as ones a push also goes to
    /// (`getPushDestinationNames`). Empty when the marks can't be read.
    public var pushDestinationNames: Set<ExactString>

    public init(
        all: [Remote] = [],
        defaultRemote: Remote? = nil,
        currentRemote: Remote? = nil,
        upstreamRemote: Remote? = nil,
        forkRemoteNames: Set<ExactString> = [],
        pushDestinationNames: Set<ExactString> = []
    ) {
        self.all = all
        self.defaultRemote = defaultRemote
        self.currentRemote = currentRemote
        self.upstreamRemote = upstreamRemote
        self.forkRemoteNames = forkRemoteNames
        self.pushDestinationNames = pushDestinationNames
    }

    /// The remotes the user set up: all but Espalier's fork remotes.
    public var userRemotes: [Remote] {
        all.filter { !forkRemoteNames.contains(ExactString($0.name)) }
    }

    /// The remotes a push can also go to: the user's, but the current one,
    /// which the current branch pushes to anyway.
    public var otherPushRemotes: [Remote] {
        userRemotes.filter { remote in
            !(currentRemote.map { JSCompat.strictEquals($0.name, remote.name) } ?? false)
        }
    }

    /// The remotes a push also goes to, after the current one: those of
    /// `otherPushRemotes` marked as push destinations.
    public var additionalPushRemotes: [Remote] {
        additionalPushRemotes(besides: currentRemote?.name)
    }

    /// The remotes a push to the remote named `primary` also goes to: the
    /// user's remotes marked as push destinations, but that one.
    public func additionalPushRemotes(besides primary: String?) -> [Remote] {
        userRemotes.filter { remote in
            pushDestinationNames.contains(ExactString(remote.name))
                && !(primary.map { JSCompat.strictEquals($0, remote.name) } ?? false)
        }
    }
}

/// The stash entries.
public struct StashSnapshot: Sendable, Equatable {
    /// Every stash entry, newest first, made by anything. An entry with an
    /// automatic stash marker (`!!Espalier<branch>` or
    /// `!!GitHub_Desktop<branch>`) has its branch.
    public var entries: [StashEntry] = []

    public init(entries: [StashEntry] = []) {
        self.entries = entries
    }

    /// The listed entry whose commit is `stashSha`.
    public func entry(_ stashSha: String) -> StashEntry? {
        entries.first { JSCompat.strictEquals($0.stashSha, stashSha) }
    }

    /// The entries with `branch`'s marker, newest first.
    public func entries(onBranch branch: String) -> [StashEntry] {
        entries.filter { $0.branchName.map { JSCompat.strictEquals($0, branch) } == true }
    }
}

/// An operation git has in progress in the repository, as status shows it.
public enum GitOperationInProgress: Sendable, Equatable {
    /// A merge (`MERGE_HEAD`), or a squash merge with conflicts
    /// (`SQUASH_MSG`).
    case merge(squash: Bool)
    case rebase(RebaseInternalState)
    case cherryPick
    /// A revert (`REVERT_HEAD`).
    case revert
    /// `git am` stopped on a patch (`rebase-apply/applying`), which
    /// Espalier can't continue or abort.
    case applyingPatches
    /// A bisect (`BISECT_START`), which Espalier can't continue or end.
    case bisect
}

extension GitOperationInProgress {
    /// For an operation only git can continue or abort, why Espalier can't
    /// and what to run instead; nil for the ones Espalier continues.
    public var unsupportedMessage: String? {
        switch self {
        case .applyingPatches:
            "Git is applying patches (git am) and stopped on one. Espalier can't continue or abort it: in Terminal, run git am --continue after resolving it, or git am --skip or git am --abort."
        case .bisect:
            "A bisect is in progress. Espalier can't continue or end it: in Terminal, mark commits with git bisect good or git bisect bad, and end it with git bisect reset."
        case .merge, .rebase, .cherryPick, .revert:
            nil
        }
    }

    /// For an operation only git can continue or abort, a short note that
    /// it's in progress and where to finish it; nil for the others.
    public var unsupportedSummary: String? {
        switch self {
        case .applyingPatches:
            "Git is applying patches (git am). Finish in Terminal."
        case .bisect:
            "A bisect is in progress. Finish in Terminal."
        case .merge, .rebase, .cherryPick, .revert:
            nil
        }
    }

    /// For an operation only git can continue or abort, its name for a
    /// title; nil for the others.
    public var unsupportedTitle: String? {
        switch self {
        case .applyingPatches:
            "Applying patches"
        case .bisect:
            "Bisect in progress"
        case .merge, .rebase, .cherryPick, .revert:
            nil
        }
    }
}

extension Tip {
    /// The branch, when HEAD is on one with a commit.
    public var branch: Branch? {
        if case .valid(let branch) = self { branch } else { nil }
    }

    /// Whether HEAD is on a branch with a commit (a valid tip).
    public var isValidBranch: Bool {
        branch != nil
    }

    /// The commit HEAD points at, if any.
    public var sha: String? {
        switch self {
        case .valid(let branch): branch.tip.sha
        case .detached(let sha): sha
        case .unborn, .unknown: nil
        }
    }
}

/// A tip as the refs loaded for it see it: its commit and its branch.
struct RefsTip: Equatable, Sendable {
    let sha: String?
    let branch: String?

    init(_ tip: Tip) {
        sha = tip.sha
        branch = tip.branch?.name
    }
}
