// Ported from desktop/app/src/ui/{repositories-list,clone-repository}/group-repositories.ts

import EspalierSupport
import Foundation
import GitHubKit
import GitKit

// MARK: - The repository list

/// Whose repositories a group holds, on a host with more than one account.
public enum RepositoryListGroupAccount: Hashable, Sendable {
    /// The repositories assigned to the account with this login.
    case login(String)
    /// The repositories with no account assigned.
    case unassociated
}

/// A group of the repository list.
public enum RepositoryListGroup: Hashable, Sendable {
    /// The recently selected repositories, when there are more than seven.
    case recent
    /// GitHub.com repositories of one owner; where GitHub.com has more than
    /// one account, those of them `account` says.
    case dotcom(owner: Owner, account: RepositoryListGroupAccount? = nil)
    /// GitHub Enterprise repositories of one host (`host` includes a
    /// non-default port); where the host has more than one account, those
    /// of them `account` says.
    case enterprise(host: String, account: RepositoryListGroupAccount? = nil)
    /// Every other repository, and the clones in progress.
    case other

    /// Whose repositories the group holds, when its host has more than one
    /// account.
    public var account: RepositoryListGroupAccount? {
        switch self {
        case .dotcom(_, let account), .enterprise(_, let account): account
        case .recent, .other: nil
        }
    }
}

/// A group's key without its account. Doubles as a sorting key: the keys'
/// order, ignoring case (`compareIgnoringCase`), is the order in which the
/// groups will be displayed in the repository list.
private func getBaseGroupKey(_ group: RepositoryListGroup) -> String {
    switch group {
    case .recent: "0:recent"
    case .dotcom(let owner, _): "1:dotcom:\(owner.login)"
    case .enterprise(let host, _): "2:enterprise:\(host)"
    case .other: "3:other"
    }
}

/// Returns a unique grouping key (string) for a repository group: its key
/// without the account, then the account's login, ignoring case. Among the
/// groups of one owner or host, the keys' order is the order they're
/// displayed in: by login, then the one without an account.
public func getGroupKey(_ group: RepositoryListGroup) -> String {
    let key = getBaseGroupKey(group)
    switch group.account {
    case nil: return key
    case .login(let login): return "\(key):\"\(JSCompat.toLowerCase(login))\""
    case .unassociated: return "\(key):null"
    }
}

/// Orders two strings ignoring case, then, between strings that differ only
/// in case, by code units.
private func compareIgnoringCase(_ x: String, _ y: String) -> Int {
    let ignoringCase = JSCompat.caseInsensitiveCompare(x, y)
    return ignoringCase != 0 ? ignoringCase : JSCompat.compare(x, y)
}

/// A repository in the list, or a clone in progress.
public enum RepositoryListEntry: Equatable, Sendable, Identifiable {
    case repository(RepositoryRecord)
    case clone(CloneTask)

    public var id: RepositoryListEntryID {
        switch self {
        case .repository(let record): .repository(record.id)
        case .clone(let clone): .clone(clone.id)
        }
    }

    /// The name: a repository's GitHub name or folder name, a clone's URL
    /// without `.git`.
    public var name: String {
        switch self {
        case .repository(let record): record.name
        case .clone(let clone): POSIXPath.basename(clone.url, ".git")
        }
    }

    /// The display title: the alias (if available) or the name.
    public var displayTitle: String {
        switch self {
        case .repository(let record): record.alias ?? record.name
        case .clone: name
        }
    }
}

/// What a repository list item stands for.
public enum RepositoryListEntryID: Hashable, Sendable {
    case repository(RepositoryID)
    case clone(CloneID)
}

/// An item of the repository list.
public struct RepositoryListItem: Equatable, Sendable, Identifiable {
    /// What the filter matches: the display title, and for a repository its
    /// owner and name (`nameOf`), then its account ("@login") where
    /// `accountLogin` says one.
    public let text: [String]
    public let id: RepositoryListEntryID
    public let repository: RepositoryListEntry
    /// Whether the title repeats where it would be ambiguous: within an
    /// Enterprise group, or, in the recent group, anywhere in the list. The
    /// UI shows the owner then.
    public let needsDisambiguation: Bool
    /// The login of the account the repository is assigned to, where its
    /// host has more than one account.
    public let accountLogin: String?
    /// Where the repository's HEAD is; nil until its status has loaded.
    public let head: RepositoryIndicator.Head?
    public let aheadBehind: AheadBehind?
    public let changedFilesCount: Int
    /// The operation git stopped in, if any.
    public let stoppedOperation: RepositoryIndicator.StoppedOperation?
    /// How many of the changed files have conflicts left to resolve.
    public let conflictedFilesCount: Int
}

/// One group of the repository list, its items sorted by title.
public struct RepositoryListGroupItems: Equatable, Sendable, Identifiable {
    public let identifier: RepositoryListGroup
    public let items: [RepositoryListItem]

    /// The group's key (`getGroupKey`).
    public var id: String {
        getGroupKey(identifier)
    }
}

/// The recent group shows only with more repositories than this.
let recentRepositoriesThreshold = 7

/// Groups the repository list: the recent group (with more than seven
/// entries; its repositories stay in their own groups too), then
/// GitHub.com repositories by owner, Enterprise repositories by host, and
/// the rest. Groups are in their keys' case-sensitive order; items in each
/// group sort by title, ignoring case.
///
/// Where a host has more than one account, among those signed in and those
/// its repositories are assigned to, each of its groups holds one account's
/// repositories, or those with none.
///
/// - Parameters:
///   - repositories: The repositories, then the clones in progress.
///   - localRepositoryStateLookup: The indicators, for the badges.
///   - recentRepositories: The recently selected repositories.
///   - accounts: The accounts signed in.
public func groupRepositories(
    _ repositories: [RepositoryListEntry],
    _ localRepositoryStateLookup: [RepositoryID: RepositoryIndicator],
    _ recentRepositories: [RepositoryID],
    _ accounts: [AccountIdentity] = []
) -> [RepositoryListGroupItems] {
    let includeRecentGroup = repositories.count > recentRepositoriesThreshold
    let recentSet = includeRecentGroup ? Set(recentRepositories) : nil
    let multiAccountEndpoints = multiAccountEndpoints(repositories, accounts)

    var keys: [String] = []
    var groups: [String: (group: RepositoryListGroup, repositories: [RepositoryListEntry])] = [:]
    func addToGroup(_ group: RepositoryListGroup, _ repository: RepositoryListEntry) {
        let key = getGroupKey(group)
        if groups[key] == nil {
            keys.append(key)
            groups[key] = (group, [])
        }
        groups[key]?.repositories.append(repository)
    }

    for repository in repositories {
        if case .repository(let record) = repository, recentSet?.contains(record.id) == true {
            addToGroup(.recent, repository)
        }
        addToGroup(groupForRepository(repository, multiAccountEndpoints), repository)
    }

    // Titles in every group but the recent one, whose repositories are by
    // definition in another group too.
    var allNames: [ExactString: Int] = [:]
    for key in keys {
        guard let group = groups[key], group.group != .recent else {
            continue
        }
        for repository in group.repositories {
            allNames[ExactString(repository.displayTitle), default: 0] += 1
        }
    }

    // By owner or host first, so one's groups stay together whatever their
    // accounts' logins.
    return keys
        .compactMap { groups[$0] }
        .map { (base: getBaseGroupKey($0.group), key: getGroupKey($0.group), group: $0) }
        .sorted { x, y in
            switch compareIgnoringCase(x.base, y.base) {
            case 0: compareIgnoringCase(x.key, y.key) < 0
            case let result: result < 0
            }
        }
        .map { keyed in
            RepositoryListGroupItems(
                identifier: keyed.group.group,
                items: toSortedListItems(keyed.group.group, keyed.group.repositories, localRepositoryStateLookup, allNames: allNames, multiAccountEndpoints: multiAccountEndpoints)
            )
        }
}

private func groupForRepository(_ repository: RepositoryListEntry, _ multiAccountEndpoints: Set<String>) -> RepositoryListGroup {
    if case .repository(let record) = repository, let gitHubRepository = record.gitHubRepository {
        let account: RepositoryListGroupAccount? = multiAccountEndpoints.contains(JSCompat.toLowerCase(gitHubRepository.endpoint))
            ? record.accountLogin.map(RepositoryListGroupAccount.login) ?? .unassociated
            : nil
        return isDotCom(gitHubRepository.endpoint)
            ? .dotcom(owner: gitHubRepository.owner, account: account)
            : .enterprise(host: hostForEndpoint(gitHubRepository.endpoint), account: account)
    }
    return .other
}

/// The endpoints, lowercased, with more than one account: the accounts
/// signed in, and those GitHub repositories are assigned to, by login
/// ignoring case.
private func multiAccountEndpoints(_ repositories: [RepositoryListEntry], _ accounts: [AccountIdentity]) -> Set<String> {
    var loginsByEndpoint: [String: Set<String>] = [:]
    func retain(_ identity: AccountIdentity) {
        loginsByEndpoint[JSCompat.toLowerCase(identity.endpoint), default: []].insert(JSCompat.toLowerCase(identity.login))
    }
    accounts.forEach(retain)
    for case .repository(let record) in repositories where record.gitHubRepository != nil {
        if let identity = record.accountIdentity {
            retain(identity)
        }
    }
    return Set(loginsByEndpoint.filter { $0.value.count > 1 }.keys)
}

/// `new URL(getHTMLURL(endpoint)).host`: the host name, lowercased, with a
/// port that isn't the scheme's default.
private func hostForEndpoint(_ endpoint: String) -> String {
    let htmlURL = getHTMLURL(endpoint)
    guard let components = URLComponents(string: htmlURL), let host = components.host, !host.isEmpty else {
        return htmlURL
    }
    let hostname = host.lowercased()
    guard let port = components.port else {
        return hostname
    }
    let scheme = components.scheme?.lowercased()
    if scheme == "https" && port == 443 || scheme == "http" && port == 80 {
        return hostname
    }
    return "\(hostname):\(port)"
}

private func toSortedListItems(
    _ group: RepositoryListGroup,
    _ repositories: [RepositoryListEntry],
    _ localRepositoryStateLookup: [RepositoryID: RepositoryIndicator],
    allNames: [ExactString: Int],
    multiAccountEndpoints: Set<String>
) -> [RepositoryListItem] {
    var groupNames: [ExactString: Int] = [:]
    if group != .recent {
        for repository in repositories {
            groupNames[ExactString(repository.displayTitle), default: 0] += 1
        }
    }

    let isEnterprise = if case .enterprise = group { true } else { false }
    let items = repositories.map { repository in
        let title = repository.displayTitle
        // If the repository is in the enterprise group and has a duplicate
        // name in the group, we need to disambiguate it. We don't have to
        // disambiguate repositories in the 'dotcom' group because they are
        // already grouped by owner. If the repository is in the 'recent'
        // group and has a duplicate name in any group, we need to
        // disambiguate it.
        return listItem(
            repository,
            title: title,
            localRepositoryStateLookup,
            needsDisambiguation: (groupNames[ExactString(title)] ?? 0) > 1 && isEnterprise
                || (allNames[ExactString(title)] ?? 0) > 1 && group == .recent,
            multiAccountEndpoints: multiAccountEndpoints
        )
    }
    return sortedByTitle(items)
}

/// A list item for a repository or a clone, with its badges.
private func listItem(
    _ repository: RepositoryListEntry,
    title: String,
    _ localRepositoryStateLookup: [RepositoryID: RepositoryIndicator],
    needsDisambiguation: Bool,
    multiAccountEndpoints: Set<String>
) -> RepositoryListItem {
    let repositoryState: RepositoryIndicator?
    let text: [String]
    var accountLogin: String?
    switch repository {
    case .repository(let record):
        repositoryState = localRepositoryStateLookup[record.id]
        if let endpoint = record.gitHubRepository?.endpoint, multiAccountEndpoints.contains(JSCompat.toLowerCase(endpoint)) {
            accountLogin = record.accountLogin
        }
        text = [title, nameOf(record)] + (accountLogin.map { ["@\($0)"] } ?? [])
    case .clone:
        repositoryState = nil
        text = [title]
    }
    return RepositoryListItem(
        text: text,
        id: repository.id,
        repository: repository,
        needsDisambiguation: needsDisambiguation,
        accountLogin: accountLogin,
        head: repositoryState?.head,
        aheadBehind: repositoryState?.aheadBehind,
        changedFilesCount: repositoryState?.changedFilesCount ?? 0,
        stoppedOperation: repositoryState?.stoppedOperation,
        conflictedFilesCount: repositoryState?.conflictedFilesCount ?? 0
    )
}

/// Items by title, ignoring case, stably (as
/// `JSCompat.caseInsensitiveCompare` sorts): each title lowercased once,
/// then compared by its UTF-16 code units as `JSCompat.compare` does,
/// without decoding the strings again for every comparison.
private func sortedByTitle(_ items: [RepositoryListItem]) -> [RepositoryListItem] {
    // An item's first text is its title.
    let keyed = items.enumerated().map { offset, item in
        (offset: offset, key: Array(JSCompat.toLowerCase(item.text[0]).utf16), item: item)
    }
    return keyed
        .sorted { x, y in
            switch compareCodeUnits(x.key, y.key) {
            case 0: x.offset < y.offset
            case let result: result < 0
            }
        }
        .map(\.item)
}

/// -1, 0, or 1, as JavaScript compares strings: code unit by code unit,
/// then by length.
func compareCodeUnits(_ x: [UInt16], _ y: [UInt16]) -> Int {
    for (a, b) in zip(x, y) where a != b {
        return a < b ? -1 : 1
    }
    return x.count == y.count ? 0 : (x.count < y.count ? -1 : 1)
}

/// Sorts as JavaScript's `Array.prototype.sort` does with `compare`:
/// stably, keeping the order of items that compare equal.
func stableSorted<Element>(_ elements: [Element], by compare: (Element, Element) -> Int) -> [Element] {
    elements.enumerated()
        .sorted { x, y in
            let result = compare(x.element, y.element)
            return result != 0 ? result < 0 : x.offset < y.offset
        }
        .map(\.element)
}

extension AppModel {
    /// The repository list as the repository popover groups it: the
    /// repositories, then the clones in progress, with their badges and the
    /// recent group (`groupRepositories`).
    public var repositoryListGroups: [RepositoryListGroupItems] {
        groupRepositories(
            repositories.map(RepositoryListEntry.repository) + clones.clones.map(RepositoryListEntry.clone),
            indicators,
            recentRepositoryIDs,
            accounts.accounts.map(\.identity)
        )
    }

    /// A repository's availability if its model exists (it's been selected,
    /// added, or refreshed), without making one: nil otherwise. The list's
    /// rows read it for every repository.
    public func availability(of id: RepositoryID) -> RepositoryAvailability? {
        models[id]?.availability
    }
}

// MARK: - Repositories to clone

/// The identifier for the "Your Repositories" grouping.
public let yourRepositoriesIdentifier = "your-repositories"

/// What a repository to clone is, for its icon: private, a fork, or neither.
public enum CloneableRepositoryKind: Hashable, Sendable {
    case `private`
    case fork
    case repository
}

/// A repository in the clone list.
public struct CloneableRepositoryListItem: Hashable, Sendable, Identifiable {
    /// The identifier for the item: the repository's web page.
    public let id: String

    /// The search text: `owner/name`.
    public let text: [String]

    /// The name of the repository.
    public let name: String

    /// The icon for the repo.
    public let kind: CloneableRepositoryKind

    /// The clone URL.
    public let url: String

    /// Whether or not the repository is archived
    public let archived: Bool
}

/// One owner's repositories in the clone list.
public struct CloneableRepositoryGroup: Hashable, Sendable, Identifiable {
    /// `yourRepositoriesIdentifier`, or the owner's login.
    public let identifier: String
    /// The owner, as the API gave it, whose avatar leads the group.
    public let owner: APIIdentity
    public let items: [CloneableRepositoryListItem]

    public var id: String {
        identifier
    }
}

private func getKind(_ gitHubRepo: APIRepository) -> CloneableRepositoryKind {
    if gitHubRepo.private {
        return .private
    }
    if gitHubRepo.fork {
        return .fork
    }

    return .repository
}

private func toListItems(_ repositories: [APIRepository]) -> [CloneableRepositoryListItem] {
    let items = repositories.map { repo in
        CloneableRepositoryListItem(
            id: repo.htmlURL,
            text: ["\(repo.owner.login)/\(repo.name)"],
            name: repo.name,
            kind: getKind(repo),
            url: repo.cloneURL,
            archived: repo.archived
        )
    }
    return stableSorted(items) { JSCompat.compare($0.name, $1.name) }
}

/// Groups an account's repositories to clone by owner: the account's own
/// first ("Your Repositories", matching `login` ignoring case), then each
/// other owner in order ignoring case; repositories sort by name.
public func groupRepositories(_ repositories: [APIRepository], login: String) -> [CloneableRepositoryGroup] {
    var identifiers: [String] = []
    var groups: [ExactString: [APIRepository]] = [:]
    for repository in repositories {
        let identifier = JSCompat.caseInsensitiveEquals(repository.owner.login, login)
            ? yourRepositoriesIdentifier
            : repository.owner.login
        if groups[ExactString(identifier)] == nil {
            identifiers.append(identifier)
        }
        groups[ExactString(identifier), default: []].append(repository)
    }

    return identifiers
        .compactMap { identifier -> CloneableRepositoryGroup? in
            guard let repositories = groups[ExactString(identifier)], let first = repositories.first else {
                return nil
            }
            return CloneableRepositoryGroup(identifier: identifier, owner: first.owner, items: toListItems(repositories))
        }
        .sorted { x, y in
            if JSCompat.strictEquals(x.identifier, yourRepositoriesIdentifier) {
                return !JSCompat.strictEquals(y.identifier, yourRepositoriesIdentifier)
            } else if JSCompat.strictEquals(y.identifier, yourRepositoriesIdentifier) {
                return false
            } else {
                return compareIgnoringCase(x.identifier, y.identifier) < 0
            }
        }
}
