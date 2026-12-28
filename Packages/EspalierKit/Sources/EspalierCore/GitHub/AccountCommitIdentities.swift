// Ported from desktop's per-account commit identities (#23229:
// lib/managed-commit-identity.ts, and their part of accounts-store.ts and
// app-store.ts).
//
// Commits take their name and email from git's configuration, or, when the
// user chooses, from the account each repository is assigned: every account
// has a name and email of its own, filled from its profile until the user
// edits them and kept after it signs out. They reach git as environment
// variables (`CommitIdentityOverride`), so Espalier's commits never need
// git's configuration written. Other git apps get them only when the user
// turns that on (ExternalCommitIdentities.swift). A repository without an
// account keeps git's configuration.

import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import Observation
import os

private let logger = Log.logger(category: "commit-identities")

/// Where the name and email of commits come from.
public enum CommitIdentityMode: String, Sendable, Codable, CaseIterable {
    /// Git's configuration, global and each repository's own.
    case git
    /// The identity of the account each repository is assigned.
    case accounts
}

/// The name and email an account's repositories commit with.
public struct AccountCommitIdentity: Sendable, Equatable, Codable, Identifiable {
    /// The account's API endpoint.
    public var endpoint: String
    /// The account's login.
    public var login: String
    /// The account's user ID on its server, by which the identity follows
    /// a renamed login.
    public var accountID: Int?
    public var name: String
    public var email: String
    /// Whether the user edited the name; until then it follows the
    /// account's profile.
    public var nameOverridden: Bool
    /// Whether the user edited the email; until then it follows the
    /// account's preferred address.
    public var emailOverridden: Bool

    public init(
        endpoint: String,
        login: String,
        accountID: Int? = nil,
        name: String,
        email: String,
        nameOverridden: Bool = false,
        emailOverridden: Bool = false
    ) {
        self.endpoint = endpoint
        self.login = login
        self.accountID = accountID
        self.name = name
        self.email = email
        self.nameOverridden = nameOverridden
        self.emailOverridden = emailOverridden
    }

    /// The account it belongs to.
    public var account: AccountIdentity {
        AccountIdentity(endpoint: endpoint, login: login)
    }

    public var id: String {
        account.key
    }

    /// Why git wouldn't take the name or the email, if it wouldn't.
    public var problem: String? {
        commitIdentityNameProblem(name) ?? commitIdentityEmailProblem(email)
    }
}

/// The stored choice and the accounts' identities (`commit-identity-settings`).
public struct CommitIdentitySettings: Sendable, Equatable, Codable {
    public var mode: CommitIdentityMode
    public var identities: [AccountCommitIdentity]

    public init(mode: CommitIdentityMode = .git, identities: [AccountCommitIdentity] = []) {
        self.mode = mode
        self.identities = identities
    }
}

/// `identities` with each of `accounts`' entries filled from its profile:
/// the name and email follow it until the user edits them. A new account
/// gets an entry; an account that isn't among `accounts` (signed out) keeps
/// its own. A renamed account keeps its entry, under its new login; one that
/// took a login another user had gets an entry of its own in its place.
public func refreshedCommitIdentities(_ identities: [AccountCommitIdentity], from accounts: [Account]) -> [AccountCommitIdentity] {
    var result = identities
    for account in accounts {
        let index = result.firstIndex { identity in
            identity.accountID == account.id && JSCompat.caseInsensitiveEquals(identity.endpoint, account.endpoint)
        } ?? result.firstIndex { $0.account == account.identity }
        let previous = index.map { result[$0] }.flatMap { $0.accountID == nil || $0.accountID == account.id ? $0 : nil }
        let refreshed = AccountCommitIdentity(
            endpoint: account.endpoint,
            login: account.login,
            accountID: account.id,
            name: previous?.nameOverridden == true ? previous?.name ?? "" : account.friendlyName,
            email: previous?.emailOverridden == true ? previous?.email ?? "" : lookupPreferredEmail(account),
            nameOverridden: previous?.nameOverridden ?? false,
            emailOverridden: previous?.emailOverridden ?? false
        )
        if let index {
            result[index] = refreshed
            result = result.enumerated().filter { $0.offset == index || $0.element.account != account.identity }.map(\.element)
        } else {
            result.append(refreshed)
        }
    }
    return result
}

/// Why `name` can't be an account's commit name, if it can't.
public func commitIdentityNameProblem(_ name: String) -> String? {
    if JSCompat.trim(name).isEmpty {
        return "Enter a name."
    }
    if !gitAuthorNameIsValid(name) {
        return invalidGitAuthorNameMessage
    }
    if name.unicodeScalars.contains(where: { $0 == "\0" || $0 == "\r" || $0 == "\n" }) {
        return "The name can't contain line breaks."
    }
    return nil
}

/// Why `email` can't be an account's commit email, if it can't.
public func commitIdentityEmailProblem(_ email: String) -> String? {
    if JSCompat.trim(email).isEmpty {
        return "Enter an email."
    }
    if email.unicodeScalars.contains(where: { $0 == "\0" || $0 == "\r" || $0 == "\n" || $0 == "<" || $0 == ">" }) {
        return "The email can't contain angle brackets or line breaks."
    }
    return nil
}

/// The host of an account's endpoint as messages name it: `GitHub.com`,
/// `ghe.example.com`.
public func friendlyHost(ofEndpoint endpoint: String) -> String {
    isDotCom(endpoint) ? "GitHub.com" : ((try? JSURL(getHTMLURL(endpoint)))?.host ?? endpoint)
}

/// The accounts' commit identities and whether repositories use them.
@MainActor @Observable
public final class CommitIdentitiesModel {
    public private(set) var settings: CommitIdentitySettings

    @ObservationIgnored private let store: PreferenceStore
    @ObservationIgnored weak var app: AppModel?

    init(store: PreferenceStore) {
        self.store = store
        settings = store.getObject(PreferenceKey.commitIdentitySettings, as: CommitIdentitySettings.self) ?? CommitIdentitySettings()
    }

    /// Where the name and email of commits come from.
    public var mode: CommitIdentityMode {
        settings.mode
    }

    /// The identity of `account`, if it ever signed in.
    public func identity(for account: AccountIdentity) -> AccountCommitIdentity? {
        settings.identities.first { $0.account == account }
    }

    /// The identities Settings lists: those of the signed-in accounts, in
    /// their order, then those of signed-out accounts repositories are
    /// still assigned.
    public var listedIdentities: [AccountCommitIdentity] {
        guard let app else {
            return settings.identities
        }
        let signedIn = app.accounts.accounts.compactMap { identity(for: $0.identity) }
        let assigned = Set(app.repositories.compactMap(\.accountIdentity))
        let signedOut = settings.identities.filter { identity in
            assigned.contains(identity.account) && !signedIn.contains { $0.account == identity.account }
        }
        return signedIn + signedOut
    }

    /// Chooses where the name and email of commits come from.
    public func setMode(_ mode: CommitIdentityMode) {
        guard mode != settings.mode else {
            return
        }
        logger.info("Commits take their identity from \(mode.rawValue, privacy: .public)")
        settings.mode = mode
        didChange()
    }

    /// Edits `account`'s identity: the name, the email, or both. An edited
    /// field stops following the account's profile. Nothing changes, and
    /// false is returned, when the account has no identity or the result
    /// isn't one git takes (`AccountCommitIdentity.problem`).
    @discardableResult
    public func update(_ account: AccountIdentity, name: String? = nil, email: String? = nil) -> Bool {
        guard let index = settings.identities.firstIndex(where: { $0.account == account }) else {
            return false
        }
        var identity = settings.identities[index]
        if let name, !JSCompat.strictEquals(name, identity.name) {
            identity.name = name
            identity.nameOverridden = true
        }
        if let email, !JSCompat.strictEquals(email, identity.email) {
            identity.email = email
            identity.emailOverridden = true
        }
        guard identity.problem == nil else {
            return false
        }
        guard identity != settings.identities[index] else {
            return true
        }
        settings.identities[index] = identity
        didChange()
        return true
    }

    /// The signed-in accounts loaded or changed: their identities follow
    /// their profiles, and a new account gets one.
    func accountsDidChange(_ accounts: [Account]) {
        let refreshed = refreshedCommitIdentities(settings.identities, from: accounts)
        guard refreshed != settings.identities else {
            return
        }
        settings.identities = refreshed
        didChange()
    }

    // MARK: Resolving

    /// Where the identity of commits in the repository comes from: its
    /// assigned account's identity when repositories use them and it has an
    /// account; otherwise git's configuration.
    public func source(for record: RepositoryRecord) -> CommitIdentitySource {
        guard settings.mode == .accounts, let account = record.accountIdentity else {
            return .gitConfiguration
        }
        let host = friendlyHost(ofEndpoint: account.endpoint)
        guard let identity = identity(for: account) else {
            return .unavailable(
                "@\(account.login) on \(host) has no commit name and email yet. Sign in to it once, or choose another account for this repository."
            )
        }
        guard identity.problem == nil else {
            return .unavailable(
                "The commit name or email of @\(account.login) on \(host) isn't valid. Change it in Settings \u{25B8} Git."
            )
        }
        return .override(CommitIdentityOverride(name: identity.name, email: identity.email))
    }

    /// `source(for:)` of the repository git runs in at `path`; git's
    /// configuration when it isn't in the list.
    func source(atPath path: String) -> CommitIdentitySource {
        guard settings.mode == .accounts, let record = app?.repositoryRecord(runningGitAt: path) else {
            return .gitConfiguration
        }
        return source(for: record)
    }

    private func didChange() {
        store.setObject(PreferenceKey.commitIdentitySettings, settings)
        app?.externalCommitIdentities.setNeedsSync()
        // The author the selected repository shows is git's answer.
        app?.selectedRepository?.requestRefresh(.metadata, reason: .user)
    }
}

/// The accounts' commit identities, for git (`GitRuntime.commitIdentity`).
///
/// The git runtime is made before the app model, so the model attaches
/// itself once it exists; until then every commit uses git's configuration.
public final class CommitIdentityResolver: GitCommitIdentityProvider {
    @MainActor private weak var app: AppModel?

    public nonisolated init() {}

    /// Connects the app whose repositories git runs in.
    @MainActor
    func attach(to app: AppModel) {
        self.app = app
    }

    @MainActor
    public func commitIdentitySource(atPath path: String) async -> CommitIdentitySource {
        app?.commitIdentities.source(atPath: path) ?? .gitConfiguration
    }
}
