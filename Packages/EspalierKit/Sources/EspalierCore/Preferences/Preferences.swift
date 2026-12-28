import EspalierSupport
import Foundation
import GitKit
import Observation

/// The settings' keys, as stored (two of them really end in `Key`).
public enum PreferenceKey {
    // Confirmations.
    /// Where commits' name and email come from, and the accounts'
    /// identities (`CommitIdentitySettings`, as JSON).
    public static let commitIdentitySettings = "commit-identity-settings"
    /// Whether other git apps get the accounts' identities
    /// (`ExternalCommitIdentities.isOn`).
    public static let commitIdentitiesInOtherApps = "commit-identities-in-other-apps"
    /// What Espalier installed for other git apps
    /// (`ExternalIdentityInstallation`, as JSON).
    public static let externalCommitIdentities = "external-commit-identities"
    public static let confirmRepoRemoval = "confirmRepoRemoval"
    public static let confirmDiscardChanges = "confirmDiscardChanges"
    public static let confirmDiscardChangesPermanently = "confirmDiscardChangesPermanentlyKey"
    public static let confirmDiscardStash = "confirmDiscardStash"
    public static let confirmCheckoutCommit = "confirmCheckoutCommit"
    public static let confirmForcePush = "confirmForcePush"
    public static let confirmUndoCommit = "confirmUndoCommit"
    public static let confirmCommitFilteredChanges = "confirmCommitFilteredChangesKey"
    public static let confirmCommitMessageOverride = "confirmCommitMessageOverride"
    public static let confirmWorktreeRemoval = "confirmWorktreeRemoval"
    public static let confirmQuitWithUnfinishedMessage = "confirm-quit-with-unfinished-message"

    // Behavior.
    public static let uncommittedChangesStrategy = "uncommittedChangesStrategyKind"
    public static let showCommitLengthWarning = "showCommitLengthWarning"
    public static let repositoryIndicatorsEnabled = "enable-repository-indicators"
    public static let commitSpellcheckEnabled = "commit-spellcheck-enabled"
    public static let highSignalNotificationsEnabled = "high-signal-notifications-enabled"
    public static let alwaysShowWorktreeList = "always-show-worktree-list"
    public static let askToMoveToApplicationsFolder = "askToMoveToApplicationsFolder"
    public static let hasShownWelcomeFlow = "has-shown-welcome-flow"
    /// Whether Espalier has an item in the menu bar, Espalier's own.
    public static let showsMenuBarItem = "show-menu-bar-item"
    /// Whether Espalier keeps running after Command-Q, Espalier's own.
    public static let keepsRunningAfterQuit = "keep-running-after-quit"
    public static let pullRequestSuggestedNextAction = "pull-request-suggested-next-action-key"
    public static let lastCloneLocation = "last-clone-location"
    public static let useExternalCredentialHelper = EspalierCore.useExternalCredentialHelperKey
    public static let hooksEnvEnabled = "git-hooks-env-enabled"
    public static let cacheHooksEnv = "git-cache-hooks-env"

    // Watched folders, Espalier's own.
    /// The folders Espalier finds repositories in.
    public static let watchedFolders = "watched-folders"
    /// The repositories the scans of the watched folders skip.
    public static let watchedFolderExclusions = "watched-folder-exclusions"

    // Appearance and formatting.
    /// The appearance: System, Light, or Dark (`ApplicationTheme`).
    public static let theme = "theme"
    /// The palette (`DesignPalette`), Espalier's own.
    public static let designPalette = "design-palette"
    /// The background tint (`BackgroundTint`), Espalier's own.
    public static let designBackground = "design-background"
    public static let underlineLinks = "underline-links"
    public static let preferAbsoluteDates = "preferAbsoluteDates"
    public static let tabSize = "tab-size"
    public static let numberFormat = "numberFormat"
    public static let dateFormat = "dateFormat"
    public static let timeFormat = "timeFormat"
    /// The sidebar's form (`SidebarStyle`), Espalier's own.
    public static let sidebarStyle = "sidebar-style"

    // Home, the shelf, and their pieces of work, Espalier's own.
    /// Whether the window opens to Home and offers it.
    public static let showsHome = "shows-home"
    /// How the shelf is arranged (`RepositoryArrangement`).
    public static let repositoryArrangement = "repository-arrangement"

    /// Whether a kind of activity counts: it orders the pieces of work and
    /// makes one unseen.
    public static func recentActivity(_ kind: WorktreeActivityKind) -> String {
        "recent-activity-\(kind.rawValue)"
    }

    /// Whether a reason counts toward a piece of work needing the user.
    public static func needsYou(_ reason: NeedsYouReason) -> String {
        "needs-you-\(reason.rawValue)"
    }

    // Paired iPhones.
    /// The channels of the paired iPhones, whose pairings are in the
    /// Keychain (`PhoneModel`).
    static let pairedPhones = "paired-iphones"
    /// The channels of unpaired iPhones that the relay is still to forget
    /// (`PhoneClosings`).
    static let closingPhones = "unpaired-iphones"
    /// When Live Activities were started whose tokens haven't come
    /// (`PhoneNotifier`).
    static let phoneActivityStarts = "iphone-live-activity-starts"
    public static let notifiesPhoneWhenQuiet = "notify-iphone-when-quiet"
    public static let notifiesPhoneWhenNeeded = "notify-iphone-when-needed"
    public static let showsPhoneLiveActivity = "show-iphone-live-activity"

    // Diffs.
    public static let imageDiffType = "image-diff-type"
    public static let hideWhitespaceInChangesDiff = "hide-whitespace-in-changes-diff"
    public static let hideWhitespaceInHistoryDiff = "hide-whitespace-in-diff"
    public static let hideWhitespaceInPullRequestDiff = "hide-whitespace-in-pull-request-diff"
    public static let showSideBySideDiff = "show-side-by-side-diff"
    /// The code text size (a factor of the actual size).
    public static let codeTextSize = "diff-code-text-size"
    /// Wrap long lines in diffs.
    public static let wrapDiffLines = "diff-wrap-lines"

    // History.
    /// Whether History shows the simple list or the graph.
    public static let historyStyle = "history-style"

    // Editor and shell (`IntegrationSettings`).
    public static let externalEditor = "externalEditor"
    public static let shell = "shell"
    public static let useCustomEditor = "use-custom-editor"
    public static let customEditor = "custom-editor"
    public static let useCustomShell = "use-custom-shell"
    public static let customShell = "custom-shell"
    /// Espalier's: whether GitHub's "Open with GitHub Desktop" links open
    /// in Espalier.
    public static let openGitHubDesktopLinks = "open-github-desktop-links"

    // AI (the AI model's).
    /// Whether AI features are on at all.
    public static let aiFeaturesEnabled = "ai-features-enabled"
    public static let alwaysUseAIForConflictResolution = "always-use-copilot-for-conflict-resolution"
    public static let byokProviders = "copilot-byok-providers"
    public static let aiModelSelections = "ai-model-selections"
    public static let aiDataConsents = "ai-data-consents"
}

/// What the pull request button does by default.
public enum PullRequestSuggestedNextAction: String, Sendable, Hashable, CaseIterable {
    case previewPullRequest = "PreviewPullRequest"
    case createPullRequest = "CreatePullRequest"
}

/// The default PR action.
public let defaultPullRequestSuggestedNextAction: PullRequestSuggestedNextAction = .previewPullRequest

/// The app's appearance: the Mac's, or always light or always dark. The raw
/// values are the ones stored.
public enum ApplicationTheme: String, Sendable, Hashable, CaseIterable {
    case system, light, dark
}

/// Espalier's palette: the accent color and the colors made from it (links,
/// the prominent fill, selected items' tints), each a hue of its own. In the
/// order Settings shows them; the raw values are the ones stored.
public enum DesignPalette: String, Sendable, Hashable, CaseIterable {
    /// The Mac's accent color.
    case system
    case blueberry, slate
    case iris
    case lagoon, plum
    case tangerine, magenta, volt
    /// White prominent fills; what's drawn in the accent is ink on light
    /// surfaces and white on dark ones.
    case white
}

/// The tint of the theme's backgrounds: its panes, sidebar, fields, and
/// lines, in the order Settings shows them. The raw values are the ones
/// stored.
public enum BackgroundTint: String, Sendable, Hashable, CaseIterable {
    /// The theme's own backgrounds.
    case own
    case neutral, warm, cool, sage, rose, lavender
}

/// The sidebar's form. The raw values are the ones stored.
public enum SidebarStyle: String, Sendable, Hashable, CaseIterable {
    /// The full sidebar, hidden as each window opens: Changes and History
    /// are in the toolbar while it's hidden.
    case hidden
    /// A narrow rail of icons: Changes and History, and the repository's
    /// sections, whose lists open in popovers.
    case icons
}

/// How the shelf's pieces of work that aren't pinned are arranged
/// (`makeShelf`). The raw values are the ones stored.
public enum RepositoryArrangement: String, Sendable, Hashable, CaseIterable {
    /// The one with the latest activity first, whatever its phase.
    case recentActivity = "recent-activity"
    /// By phase: Needs You, then In Progress, each the latest activity
    /// first.
    case needsYou = "needs-you"
}

/// A reason a piece of work needs the user (`PieceOfWork`). The raw values
/// are the ones stored, each in its own key (`PreferenceKey.needsYou(_:)`).
public enum NeedsYouReason: String, Sendable, Hashable, CaseIterable {
    /// It has uncommitted changes.
    case uncommittedChanges = "uncommitted-changes"
    /// It has commits to push.
    case commitsToPush = "commits-to-push"
    /// A rebase, merge, cherry-pick, or revert stopped in it.
    case stoppedOperation = "stopped-operation"
    /// Its pull request's checks are failing, or changes were requested.
    case pullRequestAttention = "pull-request-attention"
    /// It has commits to pull.
    case commitsToPull = "commits-to-pull"
    /// Its branch is pushed and has no pull request.
    case branchWithoutPullRequest = "branch-without-pull-request"
    /// Its branch was merged and is ready to clean up: it isn't the default
    /// branch, its merged pull request's head is the branch's tip, and the
    /// worktree has no changed files.
    case mergedReadyToCleanUp = "merged-ready-to-clean-up"

    /// Whether the reason counts until the user says otherwise.
    public var isOnByDefault: Bool {
        switch self {
        case .uncommittedChanges, .commitsToPush, .stoppedOperation, .pullRequestAttention, .mergedReadyToCleanUp: true
        case .commitsToPull, .branchWithoutPullRequest: false
        }
    }
}

/// The settings the pieces of work, the board, and the shelf read
/// (`makePiecesOfWork`, `makeShelf`).
public struct WorkSettings: Sendable, Equatable {
    /// How the shelf is arranged.
    public var arrangement: RepositoryArrangement
    /// The kinds of activity that count: they order the pieces of work and
    /// make one unseen.
    public var activityKinds: Set<WorktreeActivityKind>
    /// The reasons that count toward a piece of work needing the user.
    public var needsYouReasons: Set<NeedsYouReason>

    /// The settings; a new install's by default.
    public init(
        arrangement: RepositoryArrangement = .recentActivity,
        activityKinds: Set<WorktreeActivityKind> = Set(WorktreeActivityKind.allCases.filter(\.isOnByDefault)),
        needsYouReasons: Set<NeedsYouReason> = Set(NeedsYouReason.allCases.filter(\.isOnByDefault))
    ) {
        self.arrangement = arrangement
        self.activityKinds = activityKinds
        self.needsYouReasons = needsYouReasons
    }
}

/// The app's settings.
///
/// Each property loads from its key when the model is made and writes its
/// key when it changes; nothing is written until then, so a setting the user
/// never changed follows the default. Values are written as property-list types.
/// Settings that GitKit and the trampoline read themselves (the hooks
/// environment, the external credential helper) go through their own
/// functions, so a change takes effect at the next git command.
@MainActor @Observable
public final class Preferences {
    public let store: PreferenceStore

    /// - Parameters:
    ///   - store: The settings' storage.
    ///   - homeDirectory: The home directory `lastCloneLocation`'s default is in.
    ///   - locale: The region `numberFormat`'s default follows.
    public init(store: PreferenceStore, homeDirectory: String = NSHomeDirectory(), locale: Locale = .autoupdatingCurrent) {
        self.store = store
        self.locale = locale
        defaultCloneLocation = POSIXPath.join(homeDirectory, "Developer")

        confirmRepositoryRemoval = store.getBoolean(PreferenceKey.confirmRepoRemoval, true)
        confirmDiscardChanges = store.getBoolean(PreferenceKey.confirmDiscardChanges, true)
        confirmDiscardChangesPermanently = store.getBoolean(PreferenceKey.confirmDiscardChangesPermanently, true)
        confirmDiscardStash = store.getBoolean(PreferenceKey.confirmDiscardStash, true)
        confirmCheckoutCommit = store.getBoolean(PreferenceKey.confirmCheckoutCommit, true)
        confirmForcePush = store.getBoolean(PreferenceKey.confirmForcePush, true)
        confirmUndoCommit = store.getBoolean(PreferenceKey.confirmUndoCommit, true)
        confirmCommitFilteredChanges = store.getBoolean(PreferenceKey.confirmCommitFilteredChanges, true)
        confirmCommitMessageOverride = store.getBoolean(PreferenceKey.confirmCommitMessageOverride, true)
        confirmWorktreeRemoval = store.getBoolean(PreferenceKey.confirmWorktreeRemoval, true)
        confirmQuitWithUnfinishedMessage = store.getBoolean(PreferenceKey.confirmQuitWithUnfinishedMessage, true)

        uncommittedChangesStrategy = store.getEnum(PreferenceKey.uncommittedChangesStrategy, UncommittedChangesStrategy.self)
            ?? defaultUncommittedChangesStrategy
        showCommitLengthWarning = store.getBoolean(PreferenceKey.showCommitLengthWarning, true)
        repositoryIndicatorsEnabled = store.getBoolean(PreferenceKey.repositoryIndicatorsEnabled, true)
        commitSpellcheckEnabled = store.getBoolean(PreferenceKey.commitSpellcheckEnabled, true)
        highSignalNotificationsEnabled = store.getBoolean(PreferenceKey.highSignalNotificationsEnabled, true)
        alwaysShowWorktreeList = store.getBoolean(PreferenceKey.alwaysShowWorktreeList, false)
        askToMoveToApplicationsFolder = store.getBoolean(PreferenceKey.askToMoveToApplicationsFolder, true)
        hasShownWelcomeFlow = store.getBoolean(PreferenceKey.hasShownWelcomeFlow, false)
        showsMenuBarItem = store.getBoolean(PreferenceKey.showsMenuBarItem, false)
        keepsRunningAfterQuit = store.getBoolean(PreferenceKey.keepsRunningAfterQuit, false)
        pullRequestSuggestedNextAction = store.getEnum(
            PreferenceKey.pullRequestSuggestedNextAction,
            PullRequestSuggestedNextAction.self
        ) ?? defaultPullRequestSuggestedNextAction
        lastCloneLocation = store.getString(PreferenceKey.lastCloneLocation).flatMap { $0.isEmpty ? nil : $0 }
            ?? defaultCloneLocation
        useExternalCredentialHelper = EspalierCore.useExternalCredentialHelper(defaults: store.defaults)
        hooksEnvEnabled = getHooksEnvEnabled(defaults: store.defaults)
        cacheHooksEnv = getCacheHooksEnv(defaults: store.defaults)

        storedWatchedFolders = standardizedAbsolutePaths(store.getStringArray(PreferenceKey.watchedFolders))
        storedWatchedFolderExclusions = standardizedAbsolutePaths(store.getStringArray(PreferenceKey.watchedFolderExclusions))

        theme = Self.storedTheme(in: store)
        designPalette = Self.storedDesignPalette(in: store)
        designBackground = Self.storedDesignBackground(in: store)
        underlineLinks = store.getBoolean(PreferenceKey.underlineLinks, true)
        preferAbsoluteDates = store.getBoolean(PreferenceKey.preferAbsoluteDates, false)
        tabSize = store.getNumber(PreferenceKey.tabSize, 4)
        pickedNumberFormat = store.getString(PreferenceKey.numberFormat).flatMap { key in
            numberFormats.first { numberFormatToKey($0) == key }
        }
        dateFormat = store.getString(PreferenceKey.dateFormat)
        timeFormat = store.getString(PreferenceKey.timeFormat)
        sidebarStyle = store.getEnum(PreferenceKey.sidebarStyle, SidebarStyle.self) ?? .hidden

        showsHome = store.getBoolean(PreferenceKey.showsHome, true)
        repositoryArrangement = store.getEnum(PreferenceKey.repositoryArrangement, RepositoryArrangement.self) ?? .recentActivity
        recentActivityKinds = Set(WorktreeActivityKind.allCases.filter { kind in
            store.getBoolean(PreferenceKey.recentActivity(kind), kind.isOnByDefault)
        })
        needsYouReasons = Set(NeedsYouReason.allCases.filter { reason in
            store.getBoolean(PreferenceKey.needsYou(reason), reason.isOnByDefault)
        })

        notifiesPhoneWhenQuiet = store.getBoolean(PreferenceKey.notifiesPhoneWhenQuiet, true)
        notifiesPhoneWhenNeeded = store.getBoolean(PreferenceKey.notifiesPhoneWhenNeeded, true)
        showsPhoneLiveActivity = store.getBoolean(PreferenceKey.showsPhoneLiveActivity, true)

        imageDiffType = store.getNumber(PreferenceKey.imageDiffType).flatMap(ImageDiffType.init(rawValue:)) ?? .twoUp
        hideWhitespaceInChangesDiff = store.getBoolean(PreferenceKey.hideWhitespaceInChangesDiff, false)
        hideWhitespaceInHistoryDiff = store.getBoolean(PreferenceKey.hideWhitespaceInHistoryDiff, false)
        hideWhitespaceInPullRequestDiff = store.getBoolean(PreferenceKey.hideWhitespaceInPullRequestDiff, false)
        showSideBySideDiff = store.getBoolean(PreferenceKey.showSideBySideDiff, false)
        codeTextSize = Self.loadCodeTextSize(store)
        wrapDiffLines = store.getBoolean(PreferenceKey.wrapDiffLines, true)

        historyStyle = store.getEnum(PreferenceKey.historyStyle, HistoryStyle.self) ?? .simple

        integrations = Self.loadIntegrations(store)
        openGitHubDesktopLinks = store.getBoolean(PreferenceKey.openGitHubDesktopLinks, false)
        aiFeaturesEnabled = store.getBoolean(PreferenceKey.aiFeaturesEnabled, true)
        alwaysUseAIForConflictResolution = store.getBoolean(PreferenceKey.alwaysUseAIForConflictResolution, false)
    }

    /// `~/Developer`, the clone folder until the user picks another.
    public let defaultCloneLocation: String

    // MARK: Confirmations

    /// Confirm removing a repository from the list (`confirmRepoRemoval`).
    public var confirmRepositoryRemoval: Bool {
        didSet { write(PreferenceKey.confirmRepoRemoval, confirmRepositoryRemoval, oldValue) }
    }

    /// Confirm discarding changes, of files or lines (`confirmDiscardChanges`).
    public var confirmDiscardChanges: Bool {
        didSet { write(PreferenceKey.confirmDiscardChanges, confirmDiscardChanges, oldValue) }
    }

    /// Confirm deleting discarded changes for good when moving them to the
    /// Trash fails (`confirmDiscardChangesPermanentlyKey`).
    public var confirmDiscardChangesPermanently: Bool {
        didSet { write(PreferenceKey.confirmDiscardChangesPermanently, confirmDiscardChangesPermanently, oldValue) }
    }

    /// Confirm dropping a stash (`confirmDiscardStash`).
    public var confirmDiscardStash: Bool {
        didSet { write(PreferenceKey.confirmDiscardStash, confirmDiscardStash, oldValue) }
    }

    /// Confirm checking out a commit, which detaches HEAD (`confirmCheckoutCommit`).
    public var confirmCheckoutCommit: Bool {
        didSet { write(PreferenceKey.confirmCheckoutCommit, confirmCheckoutCommit, oldValue) }
    }

    /// Warn before a force push, and before rebasing, squashing, reordering,
    /// or amending pushed commits (`confirmForcePush`).
    public var confirmForcePush: Bool {
        didSet { write(PreferenceKey.confirmForcePush, confirmForcePush, oldValue) }
    }

    /// Confirm undoing a commit (`confirmUndoCommit`).
    public var confirmUndoCommit: Bool {
        didSet { write(PreferenceKey.confirmUndoCommit, confirmUndoCommit, oldValue) }
    }

    /// Confirm committing while the file filter hides included files
    /// (`confirmCommitFilteredChangesKey`).
    public var confirmCommitFilteredChanges: Bool {
        didSet { write(PreferenceKey.confirmCommitFilteredChanges, confirmCommitFilteredChanges, oldValue) }
    }

    /// Confirm replacing a typed commit message with a generated one
    /// (`confirmCommitMessageOverride`).
    public var confirmCommitMessageOverride: Bool {
        didSet { write(PreferenceKey.confirmCommitMessageOverride, confirmCommitMessageOverride, oldValue) }
    }

    /// Confirm deleting a worktree (`confirmWorktreeRemoval`).
    public var confirmWorktreeRemoval: Bool {
        didSet { write(PreferenceKey.confirmWorktreeRemoval, confirmWorktreeRemoval, oldValue) }
    }

    /// Confirm quitting while a commit message would be lost
    /// (`confirm-quit-with-unfinished-message`).
    public var confirmQuitWithUnfinishedMessage: Bool {
        didSet { write(PreferenceKey.confirmQuitWithUnfinishedMessage, confirmQuitWithUnfinishedMessage, oldValue) }
    }

    // MARK: Behavior

    /// What switching branches does with uncommitted changes
    /// (`uncommittedChangesStrategyKind`; ask by default).
    public var uncommittedChangesStrategy: UncommittedChangesStrategy {
        didSet {
            guard uncommittedChangesStrategy != oldValue else { return }
            store.setEnum(PreferenceKey.uncommittedChangesStrategy, uncommittedChangesStrategy)
        }
    }

    /// Warn when the commit summary is long (`showCommitLengthWarning`; on
    /// by default).
    public var showCommitLengthWarning: Bool {
        didSet { write(PreferenceKey.showCommitLengthWarning, showCommitLengthWarning, oldValue) }
    }

    /// Show ahead/behind and change indicators in the repository list, and
    /// fetch in the background for them (`enable-repository-indicators`; on
    /// by default).
    public var repositoryIndicatorsEnabled: Bool {
        didSet { write(PreferenceKey.repositoryIndicatorsEnabled, repositoryIndicatorsEnabled, oldValue) }
    }

    /// Show Espalier in the menu bar (`show-menu-bar-item`; off by
    /// default).
    public var showsMenuBarItem: Bool {
        didSet { write(PreferenceKey.showsMenuBarItem, showsMenuBarItem, oldValue) }
    }

    /// Command-Q closes the windows and leaves Espalier running
    /// (`keep-running-after-quit`; off by default).
    public var keepsRunningAfterQuit: Bool {
        didSet { write(PreferenceKey.keepsRunningAfterQuit, keepsRunningAfterQuit, oldValue) }
    }

    /// Check spelling in the commit fields (`commit-spellcheck-enabled`).
    public var commitSpellcheckEnabled: Bool {
        didSet { write(PreferenceKey.commitSpellcheckEnabled, commitSpellcheckEnabled, oldValue) }
    }

    /// Notify about failed checks and pull request reviews
    /// (`high-signal-notifications-enabled`).
    public var highSignalNotificationsEnabled: Bool {
        didSet { write(PreferenceKey.highSignalNotificationsEnabled, highSignalNotificationsEnabled, oldValue) }
    }

    /// Notify the paired iPhones when work that was changing stops
    /// (`notify-iphone-when-quiet`).
    public var notifiesPhoneWhenQuiet: Bool {
        didSet { write(PreferenceKey.notifiesPhoneWhenQuiet, notifiesPhoneWhenQuiet, oldValue) }
    }

    /// Notify the paired iPhones when an operation stops, checks fail, or a
    /// review asks for changes (`notify-iphone-when-needed`).
    public var notifiesPhoneWhenNeeded: Bool {
        didSet { write(PreferenceKey.notifiesPhoneWhenNeeded, notifiesPhoneWhenNeeded, oldValue) }
    }

    /// Show what's changing now in a Live Activity on the paired iPhones
    /// (`show-iphone-live-activity`).
    public var showsPhoneLiveActivity: Bool {
        didSet { write(PreferenceKey.showsPhoneLiveActivity, showsPhoneLiveActivity, oldValue) }
    }

    /// Show the worktree list even without linked worktrees
    /// (`always-show-worktree-list`).
    public var alwaysShowWorktreeList: Bool {
        didSet { write(PreferenceKey.alwaysShowWorktreeList, alwaysShowWorktreeList, oldValue) }
    }

    /// Offer to move the app to the Applications folder at launch
    /// (`askToMoveToApplicationsFolder`).
    public var askToMoveToApplicationsFolder: Bool {
        didSet { write(PreferenceKey.askToMoveToApplicationsFolder, askToMoveToApplicationsFolder, oldValue) }
    }

    /// Whether the welcome flow has been shown (`has-shown-welcome-flow`).
    public var hasShownWelcomeFlow: Bool {
        didSet { write(PreferenceKey.hasShownWelcomeFlow, hasShownWelcomeFlow, oldValue) }
    }

    /// What the pull request button does by default
    /// (`pull-request-suggested-next-action-key`).
    public var pullRequestSuggestedNextAction: PullRequestSuggestedNextAction {
        didSet {
            guard pullRequestSuggestedNextAction != oldValue else { return }
            store.setEnum(PreferenceKey.pullRequestSuggestedNextAction, pullRequestSuggestedNextAction)
        }
    }

    /// The folder clone and create start in (`last-clone-location`):
    /// `defaultCloneLocation` until one is chosen, then the last one used.
    public var lastCloneLocation: String {
        didSet {
            guard !JSCompat.strictEquals(lastCloneLocation, oldValue) else { return }
            store.setString(PreferenceKey.lastCloneLocation, lastCloneLocation)
        }
    }

    /// Use Git Credential Manager for hosts other than GitHub
    /// (`useExternalCredentialHelper`), as the trampoline reads it.
    public var useExternalCredentialHelper: Bool {
        didSet {
            guard useExternalCredentialHelper != oldValue else { return }
            setUseExternalCredentialHelper(useExternalCredentialHelper, defaults: store.defaults)
        }
    }

    /// Run hooks in the user's login shell environment
    /// (`git-hooks-env-enabled`; on by default), as GitKit reads it.
    public var hooksEnvEnabled: Bool {
        didSet {
            guard hooksEnvEnabled != oldValue else { return }
            setHooksEnvEnabled(hooksEnvEnabled, defaults: store.defaults)
        }
    }

    /// Keep the login shell environment between operations
    /// (`git-cache-hooks-env`; on by default), as GitKit reads it.
    public var cacheHooksEnv: Bool {
        didSet {
            guard cacheHooksEnv != oldValue else { return }
            setCacheHooksEnv(cacheHooksEnv, defaults: store.defaults)
        }
    }

    // MARK: Watched folders

    /// The folders Espalier finds repositories in (`watched-folders`; none
    /// by default), in the order they were added: absolute, standardized
    /// paths (no `.` or `..`, no repeated or trailing separators), each
    /// once. Setting it standardizes the paths and drops the ones that
    /// aren't absolute or that repeat an earlier one.
    /// `AppModel.addWatchedFolder(_:)` adds a folder and scans it.
    public var watchedFolders: [String] {
        get { storedWatchedFolders }
        set { storedWatchedFolders = standardizedAbsolutePaths(newValue) }
    }

    private var storedWatchedFolders: [String] {
        didSet { write(PreferenceKey.watchedFolders, storedWatchedFolders, oldValue) }
    }

    /// The repositories the scans of the watched folders skip
    /// (`watched-folder-exclusions`), by path, as `watchedFolders` keeps
    /// paths: the ones in a watched folder that the user removed from the
    /// list, until they add them again.
    public internal(set) var watchedFolderExclusions: [String] {
        get { storedWatchedFolderExclusions }
        set { storedWatchedFolderExclusions = standardizedAbsolutePaths(newValue) }
    }

    private var storedWatchedFolderExclusions: [String] {
        didSet { write(PreferenceKey.watchedFolderExclusions, storedWatchedFolderExclusions, oldValue) }
    }

    // MARK: Appearance and formatting

    /// The app's appearance (`theme`; System, the Mac's, by default).
    public var theme: ApplicationTheme {
        didSet {
            guard theme != oldValue else { return }
            store.setEnum(PreferenceKey.theme, theme)
        }
    }

    /// The theme stored in `store`: `light` or `dark`, and anything else
    /// System. The app applies it before the model loads, so its first
    /// windows open in it.
    public static func storedTheme(in store: PreferenceStore) -> ApplicationTheme {
        store.getEnum(PreferenceKey.theme, ApplicationTheme.self) ?? .system
    }

    /// The palette (`design-palette`; Blueberry by default).
    public var designPalette: DesignPalette {
        didSet {
            guard designPalette != oldValue else { return }
            store.setEnum(PreferenceKey.designPalette, designPalette)
        }
    }

    /// The background tint (`design-background`; the theme's own by
    /// default).
    public var designBackground: BackgroundTint {
        didSet {
            guard designBackground != oldValue else { return }
            store.setEnum(PreferenceKey.designBackground, designBackground)
        }
    }

    /// The palette stored in `store`; an unknown one is Blueberry. The app
    /// applies it and the background tint before the model loads, so its
    /// first windows open in them.
    public static func storedDesignPalette(in store: PreferenceStore) -> DesignPalette {
        store.getEnum(PreferenceKey.designPalette, DesignPalette.self) ?? .blueberry
    }

    /// The background tint stored in `store`; an unknown one is the
    /// theme's own.
    public static func storedDesignBackground(in store: PreferenceStore) -> BackgroundTint {
        store.getEnum(PreferenceKey.designBackground, BackgroundTint.self) ?? .own
    }

    /// Underline links (`underline-links`).
    public var underlineLinks: Bool {
        didSet { write(PreferenceKey.underlineLinks, underlineLinks, oldValue) }
    }

    /// Show absolute dates instead of relative ones in lists
    /// (`preferAbsoluteDates`).
    public var preferAbsoluteDates: Bool {
        didSet { write(PreferenceKey.preferAbsoluteDates, preferAbsoluteDates, oldValue) }
    }

    /// The diff's tab width (`tab-size`; 4).
    public var tabSize: Int {
        didSet {
            guard tabSize != oldValue else { return }
            store.setNumber(PreferenceKey.tabSize, tabSize)
        }
    }

    /// The region the number format's default follows.
    private let locale: Locale

    /// The number format picked in Settings (`numberFormat`, stored as
    /// GitKit's `numberFormatToKey`); nil until one is picked, or when the
    /// stored one is empty or unknown.
    private var pickedNumberFormat: NumberFormat? {
        didSet {
            guard pickedNumberFormat != oldValue, let pickedNumberFormat else { return }
            store.setString(PreferenceKey.numberFormat, numberFormatToKey(pickedNumberFormat))
        }
    }

    /// The number format: the one picked, else the nearest to the region's
    /// separators (`nearestNumberFormat(to:)`), which follows the region as
    /// it changes. Setting it picks it, the region's own format too. GitKit's
    /// `getNumberFormatPreference()` reads it from the standard defaults,
    /// which are this store's in the app.
    public var numberFormat: NumberFormat {
        get { pickedNumberFormat ?? nearestNumberFormat(to: locale) }
        set { pickedNumberFormat = newValue }
    }

    /// The date format pattern (`dateFormat`), or nil for the default. The
    /// formats are the UI's, which checks the pattern.
    public var dateFormat: String? {
        didSet {
            guard dateFormat != oldValue else { return }
            store.setString(PreferenceKey.dateFormat, dateFormat)
        }
    }

    /// The time format pattern (`timeFormat`), or nil for the default; see
    /// `dateFormat`.
    public var timeFormat: String? {
        didSet {
            guard timeFormat != oldValue else { return }
            store.setString(PreferenceKey.timeFormat, timeFormat)
        }
    }

    /// The sidebar's form (`sidebar-style`; hidden by default).
    public var sidebarStyle: SidebarStyle {
        didSet {
            guard sidebarStyle != oldValue else { return }
            store.setEnum(PreferenceKey.sidebarStyle, sidebarStyle)
        }
    }

    // MARK: Home, the shelf, and their pieces of work

    /// Whether the window opens to Home and offers it (`shows-home`; on by
    /// default).
    public var showsHome: Bool {
        didSet { write(PreferenceKey.showsHome, showsHome, oldValue) }
    }

    /// How the shelf's pieces of work that aren't pinned are arranged
    /// (`repository-arrangement`; Recent Activity by default).
    public var repositoryArrangement: RepositoryArrangement {
        didSet {
            guard repositoryArrangement != oldValue else { return }
            store.setEnum(PreferenceKey.repositoryArrangement, repositoryArrangement)
        }
    }

    /// The kinds of activity that count (`recent-activity-<kind>`, one key
    /// a kind; changed files, HEAD, and the server by default, not pull
    /// requests): they order the pieces of work and decide what makes one
    /// unseen.
    public var recentActivityKinds: Set<WorktreeActivityKind> {
        didSet {
            for kind in recentActivityKinds.symmetricDifference(oldValue) {
                store.setBoolean(PreferenceKey.recentActivity(kind), recentActivityKinds.contains(kind))
            }
        }
    }

    /// The reasons that count toward a piece of work needing the user
    /// (`needs-you-<reason>`, one key a reason; uncommitted changes,
    /// commits to push, a stopped operation, pull request attention, and a
    /// merged branch ready to clean up by default, not commits to pull or a
    /// pushed branch with no pull request).
    public var needsYouReasons: Set<NeedsYouReason> {
        didSet {
            for reason in needsYouReasons.symmetricDifference(oldValue) {
                store.setBoolean(PreferenceKey.needsYou(reason), needsYouReasons.contains(reason))
            }
        }
    }

    /// The three settings above, as the pieces of work take them.
    public var workSettings: WorkSettings {
        WorkSettings(
            arrangement: repositoryArrangement,
            activityKinds: recentActivityKinds,
            needsYouReasons: needsYouReasons
        )
    }

    // MARK: Diffs

    /// How image diffs are shown (`image-diff-type`; two-up). A stored value
    /// that isn't a known type reads as two-up.
    public var imageDiffType: ImageDiffType {
        didSet {
            guard imageDiffType != oldValue else { return }
            store.setNumber(PreferenceKey.imageDiffType, imageDiffType.rawValue)
        }
    }

    /// Hide whitespace changes in the changes diff (`hide-whitespace-in-changes-diff`).
    public var hideWhitespaceInChangesDiff: Bool {
        didSet { write(PreferenceKey.hideWhitespaceInChangesDiff, hideWhitespaceInChangesDiff, oldValue) }
    }

    /// Hide whitespace changes in history diffs (`hide-whitespace-in-diff`).
    public var hideWhitespaceInHistoryDiff: Bool {
        didSet { write(PreferenceKey.hideWhitespaceInHistoryDiff, hideWhitespaceInHistoryDiff, oldValue) }
    }

    /// Hide whitespace changes in pull request diffs
    /// (`hide-whitespace-in-pull-request-diff`).
    public var hideWhitespaceInPullRequestDiff: Bool {
        didSet { write(PreferenceKey.hideWhitespaceInPullRequestDiff, hideWhitespaceInPullRequestDiff, oldValue) }
    }

    /// Show diffs side by side instead of unified (`show-side-by-side-diff`).
    public var showSideBySideDiff: Bool {
        didSet { write(PreferenceKey.showSideBySideDiff, showSideBySideDiff, oldValue) }
    }

    /// The size of code text, in diffs and file contents
    /// (`diff-code-text-size`; actual size by default). View ▸ Bigger,
    /// Smaller, and Actual Size step through `CodeTextSize.factors`.
    public var codeTextSize: CodeTextSize {
        didSet {
            guard codeTextSize != oldValue else { return }
            store.defaults.set(codeTextSize.factor, forKey: PreferenceKey.codeTextSize)
        }
    }

    /// Makes code text the next size larger; nothing at the largest size.
    public func increaseCodeTextSize() {
        codeTextSize = codeTextSize.larger
    }

    /// Makes code text the next size smaller; nothing at the smallest size.
    public func decreaseCodeTextSize() {
        codeTextSize = codeTextSize.smaller
    }

    /// Returns code text to its actual size.
    public func resetCodeTextSize() {
        codeTextSize = .actual
    }

    /// Wrap long lines in diffs (`diff-wrap-lines`; on by default).
    public var wrapDiffLines: Bool {
        didSet { write(PreferenceKey.wrapDiffLines, wrapDiffLines, oldValue) }
    }

    // MARK: History

    /// Whether History shows the current branch simply or every branch as
    /// a graph (`history-style`; simple by default, remembered app-wide).
    /// `HistoryModel.setStyle(_:)` changes it and shows it in every
    /// repository's history.
    public var historyStyle: HistoryStyle {
        didSet {
            guard historyStyle != oldValue else { return }
            store.setEnum(PreferenceKey.historyStyle, historyStyle)
        }
    }

    // MARK: Integrations and AI

    /// The external editor and shell settings, one key per setting
    /// (`externalEditor`, `shell`, `use-custom-editor`, `custom-editor`,
    /// `use-custom-shell`, `custom-shell`). Only the settings that changed
    /// are written.
    public var integrations: IntegrationSettings {
        didSet { writeIntegrations(integrations, oldValue) }
    }

    /// Whether GitHub's "Open with GitHub Desktop" links (`x-github-client`
    /// and `github-mac`) open in Espalier (`open-github-desktop-links`; off
    /// by default). Only the switch changes it, through
    /// `IntegrationsModel.setOpenGitHubDesktopLinks(_:)` once Launch Services
    /// has made the change. While it's on,
    /// `IntegrationsModel.reclaimGitHubDesktopLinks()` takes the links back
    /// from another app that has them, leaving the setting as it is.
    public internal(set) var openGitHubDesktopLinks: Bool {
        didSet { write(PreferenceKey.openGitHubDesktopLinks, openGitHubDesktopLinks, oldValue) }
    }

    /// Whether AI features are on (`ai-features-enabled`; on by default). Off
    /// means no AI anywhere: no sparkle or Generate Commit Message, no AI
    /// conflict resolution (nor its "always" setting), and no request to any
    /// provider. The AI models honor it.
    public var aiFeaturesEnabled: Bool {
        didSet { write(PreferenceKey.aiFeaturesEnabled, aiFeaturesEnabled, oldValue) }
    }

    /// Resolve conflicts with AI without asking each time
    /// (`always-use-copilot-for-conflict-resolution`).
    public var alwaysUseAIForConflictResolution: Bool {
        didSet { write(PreferenceKey.alwaysUseAIForConflictResolution, alwaysUseAIForConflictResolution, oldValue) }
    }

    // MARK: Storage

    private func write(_ key: String, _ value: Bool, _ oldValue: Bool) {
        guard value != oldValue else { return }
        store.setBoolean(key, value)
    }

    /// Writes paths when they changed, compared byte for byte.
    private func write(_ key: String, _ value: [String], _ oldValue: [String]) {
        guard value.map(ExactString.init) != oldValue.map(ExactString.init) else { return }
        store.setStringArray(key, value)
    }

    /// Reads the code text size leniently: a stored number, or a string
    /// holding one (set by hand with `defaults write`); anything else, or a
    /// value that isn't a positive finite number, is the actual size.
    private static func loadCodeTextSize(_ store: PreferenceStore) -> CodeTextSize {
        let value = store.defaults.object(forKey: PreferenceKey.codeTextSize)
        let factor: Double? = if let string = value as? String {
            Double(JSCompat.trim(string))
        } else if let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() {
            number.doubleValue
        } else {
            nil
        }
        guard let factor, factor.isFinite, factor > 0 else {
            return .actual
        }
        return CodeTextSize(factor: factor)
    }

    /// Reads each setting: an empty editor name is none, an empty or unknown
    /// shell is Terminal, and a custom integration that doesn't decode is
    /// none.
    private static func loadIntegrations(_ store: PreferenceStore) -> IntegrationSettings {
        IntegrationSettings(
            selectedExternalEditor: store.getString(PreferenceKey.externalEditor).flatMap { $0.isEmpty ? nil : $0 },
            selectedShell: store.getString(PreferenceKey.shell).flatMap { $0.isEmpty ? nil : Shell.parse($0) } ?? .default,
            useCustomEditor: store.getBoolean(PreferenceKey.useCustomEditor, false),
            customEditor: store.getObject(PreferenceKey.customEditor, as: CustomIntegration.self),
            useCustomShell: store.getBoolean(PreferenceKey.useCustomShell, false),
            customShell: store.getObject(PreferenceKey.customShell, as: CustomIntegration.self)
        )
    }

    private func writeIntegrations(_ settings: IntegrationSettings, _ old: IntegrationSettings) {
        if settings.selectedExternalEditor != old.selectedExternalEditor {
            store.setString(PreferenceKey.externalEditor, settings.selectedExternalEditor)
        }
        if settings.selectedShell != old.selectedShell {
            store.setString(PreferenceKey.shell, settings.selectedShell.rawValue)
        }
        if settings.useCustomEditor != old.useCustomEditor {
            store.setBoolean(PreferenceKey.useCustomEditor, settings.useCustomEditor)
        }
        if settings.customEditor != old.customEditor {
            store.setObject(PreferenceKey.customEditor, settings.customEditor)
        }
        if settings.useCustomShell != old.useCustomShell {
            store.setBoolean(PreferenceKey.useCustomShell, settings.useCustomShell)
        }
        if settings.customShell != old.customShell {
            store.setObject(PreferenceKey.customShell, settings.customShell)
        }
    }
}

/// How large code text is, relative to its actual size: a factor the UI
/// multiplies the code font's base size by.
public struct CodeTextSize: Sendable, Hashable, Comparable {
    /// The sizes, smallest first.
    public static let factors: [Double] = [0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2]

    /// The actual size.
    public static let actual = CodeTextSize(factor: 1)

    /// The factor, between the smallest and the largest of `factors`.
    public let factor: Double

    /// A size, clamped to the supported range; a factor that isn't finite
    /// is the actual size.
    public init(factor: Double) {
        guard factor.isFinite, let smallest = Self.factors.first, let largest = Self.factors.last else {
            self.factor = 1
            return
        }
        self.factor = min(max(factor, smallest), largest)
    }

    /// The next size up: the supported factor closest to this one, then the
    /// next larger one; at the largest, the largest.
    public var larger: CodeTextSize {
        let current = closest(in: Self.factors)
        return CodeTextSize(factor: Self.factors.first { $0 > current } ?? current)
    }

    /// The next size down: the supported factor closest to this one,
    /// searching from the largest, then the next smaller one; at the
    /// smallest, the smallest.
    public var smaller: CodeTextSize {
        let zoomOutFactors = Array(Self.factors.reversed())
        let current = closest(in: zoomOutFactors)
        return CodeTextSize(factor: zoomOutFactors.first { $0 < current } ?? current)
    }

    /// Whether this is the largest size, so code text can't grow.
    public var isLargest: Bool {
        larger == self
    }

    /// Whether this is the smallest size, so code text can't shrink.
    public var isSmallest: Bool {
        smaller == self
    }

    public static func < (lhs: CodeTextSize, rhs: CodeTextSize) -> Bool {
        lhs.factor < rhs.factor
    }

    /// The factor of `factors` nearest this one, the earlier of two equally
    /// near.
    private func closest(in factors: [Double]) -> Double {
        factors.dropFirst().reduce(factors[0]) { previous, current in
            abs(current - factor) < abs(previous - factor) ? current : previous
        }
    }
}
