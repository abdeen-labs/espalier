// Ported from desktop's multi-account stack (#23020-#23044): a repository's
// assigned account, choosing it, and clearing it.
//
// A repository's account is its GitHub repository's endpoint and its
// `accountLogin`. It's assigned when a repository is added or cloned (the
// only account that can see it, or the one the user picks), when one is
// published, and when the user picks one: in Repository Settings, the
// repository list's Account menu, or when asked. Signing in never assigns
// one; signing out clears assignments only when the user says to.
//
// A repository without a GitHub repository can have an account on any
// server, which it records (`accountEndpoint`): chosen when it's created or
// in Repository Settings. It picks the commit identity and the account
// Publish starts on, and lends no credentials; a GitHub repository on its
// server keeps it, and one on another server clears it.

import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import os

private let logger = Log.logger(category: "repository-accounts")

/// A question about a repository's account: its own, or the one for its
/// remotes on another server.
struct RepositoryAccountPromptKey: Hashable {
    let repository: RepositoryID
    /// The other server's API endpoint; nil for the repository's account.
    let remoteEndpoint: String?
}

extension AppModel {
    // MARK: Assigning

    /// Assigns `login` (nil: none) to a repository. A GitHub repository's
    /// account is on its endpoint, and the repository moves to that
    /// account's row of it. A repository without one takes the account on
    /// `endpoint`; a login without an endpoint assigns none.
    func assignAccount(_ login: String?, endpoint: String? = nil, to id: RepositoryID) {
        guard let record = record(id) else {
            return
        }
        if let gitHubRepository = record.gitHubRepository {
            setGitHubRepository(gitHubRepository, for: id, accountLogin: login)
        } else {
            let endpoint = login == nil ? nil : endpoint
            updateRecord(id) { record in
                let previous = record.accountIdentity
                record.accountLogin = endpoint == nil ? nil : login
                record.accountEndpoint = endpoint
                record.accountID = accountID(of: record.accountIdentity, previous: previous, record.accountID)
            }
        }
        if commitIdentities.mode == .accounts {
            // The repository commits as its account: the author it shows
            // is another's now.
            models[id]?.requestRefresh(.metadata, reason: .user)
        }
    }

    /// Assigns the repository the account `login` (nil: none), the user's
    /// choice, and loads its GitHub data with it: what was loaded with the
    /// account it had goes.
    ///
    /// A GitHub repository's account is on its GitHub repository's
    /// endpoint; an `endpoint` given with it must be that one, as the
    /// repository may have moved to another server since the user chose. A
    /// repository without a GitHub repository takes an account on any
    /// server, `endpoint`.
    ///
    /// - Throws: `.precondition` when the repository isn't in the list, the
    ///   account's server isn't the GitHub repository's, a repository
    ///   without one is given no `endpoint`, or the account isn't signed in.
    public func updateRepositoryAccount(_ id: RepositoryID, login: String?, endpoint: String? = nil) async throws(OperationError) {
        guard let record = record(id) else {
            throw OperationError(.precondition("The repository is no longer in the list."), operation: .assignAccount, repositoryID: id)
        }
        var assigned: AccountIdentity?
        if let login {
            let gitHubEndpoint = record.gitHubRepository?.endpoint
            if let gitHubEndpoint, let endpoint, !JSCompat.caseInsensitiveEquals(gitHubEndpoint, endpoint) {
                throw OperationError(
                    .precondition("\(record.displayName) is on \(friendlyHost(ofEndpoint: gitHubEndpoint)) now. Choose its account again."),
                    operation: .assignAccount,
                    repositoryID: id
                )
            }
            guard let accountEndpoint = gitHubEndpoint ?? endpoint else {
                throw OperationError(.precondition("\(record.displayName) isn't a GitHub repository."), operation: .assignAccount, repositoryID: id)
            }
            guard let account = accounts.account(AccountIdentity(endpoint: accountEndpoint, login: login)) else {
                throw OperationError(
                    .precondition("@\(login) isn't signed in to \(friendlyHost(ofEndpoint: accountEndpoint))."),
                    operation: .assignAccount,
                    repositoryID: id
                )
            }
            assigned = account.identity
        }
        let isUnchanged = assigned.map { $0 == record.accountIdentity } ?? (record.accountLogin == nil && record.accountEndpoint == nil)
        guard !isUnchanged else {
            return
        }
        let server = record.gitHubRepository.map { "a repository on \($0.endpoint)" } ?? "a repository without a GitHub repository"
        logger.info("Assigning \(assigned?.login ?? "no account", privacy: .public) to \(server, privacy: .public)")
        assignAccount(assigned?.login, endpoint: assigned?.endpoint, to: id)
        await repositoryAccountDidChange(id)
    }

    /// The user ID of the account being assigned: the signed-in account's.
    /// One that isn't signed in keeps the ID known when it's the account
    /// assigned `previous`ly.
    func accountID(of identity: AccountIdentity?, previous: AccountIdentity?, _ previousID: Int?) -> Int? {
        guard let identity else {
            return nil
        }
        return accounts.account(identity)?.id ?? (identity == previous ? previousID : nil)
    }

    /// Repositories follow the accounts they're assigned: one whose login
    /// was renamed on its server, known by its user ID, is assigned under
    /// its new login, and an account assigned before its ID was known gives
    /// it. A login another user has taken since is that user's only when the
    /// repository's own account isn't signed in.
    func accountAssignmentsFollowAccounts() {
        for record in repositories {
            if let identity = record.accountIdentity, let account = signedInAccount(id: record.accountID, identity) {
                if account.identity != identity {
                    logger.info("The account of a repository is now \(account.login, privacy: .public)")
                    assignAccount(account.login, endpoint: account.endpoint, to: record.id)
                } else {
                    updateRecord(record.id) { $0.accountID = account.id }
                }
            }
            if !record.remoteAccounts.isEmpty {
                updateRecord(record.id) { record in
                    record.remoteAccounts = record.remoteAccounts.map { chosen in
                        signedInAccount(id: chosen.accountID, chosen.identity).map { RemoteAccount($0) } ?? chosen
                    }
                }
            }
        }
    }

    /// The signed-in account with the user ID `id` on `identity`'s server,
    /// whatever its login is now, or else `identity`'s.
    private func signedInAccount(id: Int?, _ identity: AccountIdentity) -> Account? {
        accounts.accounts.first { $0.id == id && JSCompat.caseInsensitiveEquals($0.endpoint, identity.endpoint) }
            ?? accounts.account(identity)
    }

    /// Clears the account of every repository assigned to `identity` (the
    /// user signed out of it and asked to): they have no account until
    /// one is chosen.
    func clearAccountAssignments(_ identity: AccountIdentity) {
        for record in repositories where record.accountIdentity == identity {
            assignAccount(nil, to: record.id)
            models[record.id]?.gitHub.accountDidChange()
        }
        for record in repositories where record.remoteAccounts.contains(where: { $0.identity == identity }) {
            updateRecord(record.id) { $0.remoteAccounts.removeAll { $0.identity == identity } }
        }
    }

    /// A repository was assigned another account: drops what was loaded
    /// with the one it had (pull requests, checks, protection, rules) and,
    /// for the selected repository, loads it again with the new one.
    func repositoryAccountDidChange(_ id: RepositoryID) async {
        guard let model = models[id] else {
            return
        }
        model.gitHub.accountDidChange()
        guard case .repository(id) = selection, !model.record.isMissing else {
            return
        }
        await refreshGitHubAssociation(id)
        await model.gitHub.refreshPullRequests()
    }

    /// The signed-in accounts changed (signing in or out, a new token):
    /// each repository's checks drop what an account that's gone loaded.
    func signedInAccountsDidChange() {
        for model in models.values {
            model.gitHub.signedInAccountsDidChange()
        }
    }

    // MARK: Asking for an account

    /// The account for something the user started in a repository: its
    /// assigned account when it's signed in; otherwise, the user is asked to
    /// sign in to it again or choose another (one signed out), to choose one
    /// (none assigned), or to sign in to the repository's server (no
    /// account there), and the account picked is assigned and returned.
    ///
    /// Nil when the repository isn't on GitHub, the user cancels, or the
    /// assigned account's token can't be read from the keychain. A question
    /// already asked for the repository is joined. Work that runs in the
    /// background never asks: it uses `accounts.account(for:)`.
    public func ensureRepositoryAccount(_ id: RepositoryID) async -> Account? {
        guard let record = record(id), record.gitHubRepository != nil else {
            return nil
        }
        if let account = accounts.account(for: record) {
            return account
        }
        if let identity = record.accountIdentity, accounts.unreadableAccounts.contains(where: { $0.identity == identity }) {
            return nil
        }
        return await joinAccountPrompt(RepositoryAccountPromptKey(repository: id, remoteEndpoint: nil)) {
            await self.askForRepositoryAccount(id)
        }
    }

    /// Asks with `ask`, or joins the question already asked for `key`.
    private func joinAccountPrompt(_ key: RepositoryAccountPromptKey, _ ask: @escaping @MainActor () async -> Account?) async -> Account? {
        let task: Task<Account?, Never>
        if let pending = repositoryAccountPrompts[key] {
            task = pending
        } else {
            task = Task { await ask() }
            repositoryAccountPrompts[key] = task
            Task {
                _ = await task.value
                if self.repositoryAccountPrompts[key] == task {
                    self.repositoryAccountPrompts[key] = nil
                }
            }
        }
        return await withTaskCancellationHandler {
            await task.value
        } onCancel: {
            // The operation that asked ended (git gave up): the question
            // closes.
            task.cancel()
        }
    }

    private func askForRepositoryAccount(_ id: RepositoryID) async -> Account? {
        guard let record = record(id), let gitHubRepository = record.gitHubRepository else {
            return nil
        }
        let endpoint = gitHubRepository.endpoint
        let request = RepositoryAccountRequest(
            repositoryName: nameOf(record),
            endpoint: endpoint,
            signedOutLogin: record.accountLogin
        )
        guard let identity = await prompts.promptForRepositoryAccount(request) else {
            return nil
        }
        await accounts.reloadAccounts()
        guard let account = accounts.account(AccountIdentity(endpoint: endpoint, login: identity.login)) else {
            logger.error("The account chosen for a repository isn't signed in to \(endpoint, privacy: .public)")
            return nil
        }
        // The repository may have moved to another server meanwhile.
        guard let current = self.record(id), current.gitHubRepository?.endpoint == endpoint else {
            return nil
        }
        if !isSameLogin(current.accountLogin, account.login) {
            assignAccount(account.login, to: id)
            models[id]?.gitHub.accountDidChange()
            accounts.startTracked {
                await self.refreshGitHubAssociation(id)
            }
        }
        return account
    }

    // MARK: Remotes on other servers

    /// The account for the repository's remotes on `endpoint`, another
    /// GitHub server than its GitHub repository's: the one chosen before
    /// when it's signed in; otherwise the user is asked to choose among the
    /// accounts there, or to sign in to the chosen one again, and the answer
    /// is remembered. Nil when the user cancels. A question already asked
    /// for these remotes is joined.
    func ensureRemoteAccount(_ id: RepositoryID, endpoint: String) async -> Account? {
        guard let record = record(id) else {
            return nil
        }
        if let chosen = record.remoteAccount(on: endpoint), let account = accounts.account(chosen.identity) {
            return account
        }
        return await joinAccountPrompt(RepositoryAccountPromptKey(repository: id, remoteEndpoint: endpoint)) {
            await self.askForRemoteAccount(id, endpoint: endpoint)
        }
    }

    private func askForRemoteAccount(_ id: RepositoryID, endpoint: String) async -> Account? {
        guard let record = record(id) else {
            return nil
        }
        let request = RepositoryAccountRequest(
            repositoryName: nameOf(record),
            endpoint: endpoint,
            isForRemotes: true,
            signedOutLogin: record.remoteAccount(on: endpoint)?.login
        )
        guard let identity = await prompts.promptForRepositoryAccount(request) else {
            return nil
        }
        await accounts.reloadAccounts()
        guard let account = accounts.account(AccountIdentity(endpoint: endpoint, login: identity.login)) else {
            logger.error("The account chosen for a repository's remotes isn't signed in to \(endpoint, privacy: .public)")
            return nil
        }
        setRemoteAccount(RemoteAccount(account), on: endpoint, for: id)
        return account
    }

    /// Chooses the account the repository's remotes on `endpoint` use (nil:
    /// the only one there, or the one the user picks when git next needs
    /// it).
    ///
    /// - Throws: `.precondition` when the account isn't signed in.
    public func updateRemoteAccount(_ id: RepositoryID, endpoint: String, login: String?) throws(OperationError) {
        guard let login else {
            setRemoteAccount(nil, on: endpoint, for: id)
            return
        }
        guard let account = accounts.account(AccountIdentity(endpoint: endpoint, login: login)) else {
            throw OperationError(
                .precondition("@\(login) isn't signed in to \(friendlyHost(ofEndpoint: endpoint))."),
                operation: .assignAccount,
                repositoryID: id
            )
        }
        setRemoteAccount(RemoteAccount(account), on: endpoint, for: id)
    }

    private func setRemoteAccount(_ account: RemoteAccount?, on endpoint: String, for id: RepositoryID) {
        updateRecord(id) { record in
            record.remoteAccounts.removeAll { JSCompat.caseInsensitiveEquals($0.endpoint, endpoint) }
            if let account {
                record.remoteAccounts.append(account)
            }
        }
    }

    // MARK: Choosing an account for a remote

    /// Chooses the account for a repository at `remoteURL` being added or
    /// cloned: each signed-in account on its server is checked for access,
    /// and the user picks when several might see it
    /// (`chooseAccountForRemoteRepository`). Without `asking`, nobody is
    /// asked: when several might see it, none is chosen (`.cancelled`).
    ///
    /// - Throws: When the account the user picked can't see the repository,
    ///   or its access can't be checked.
    func chooseAccount(forRemote remoteURL: String, asking: Bool = true) async throws -> RemoteAccountChoice {
        let lookup = lookupRepositoryAccess(runtime: environment.gitHub)
        return try await chooseAccountForRemoteRepository(accounts.accounts, remoteURL, lookup: lookup) { match, candidates in
            asking ? await self.promptForRemoteAccount(match, candidates) : nil
        }
    }

    /// Asks which of `candidates` to use for the repository `match` names;
    /// the account chosen, or signed in to from the question.
    private func promptForRemoteAccount(_ match: MatchedGitHubRepository, _ candidates: [Account]) async -> Account? {
        let request = RepositoryAccountRequest(
            repositoryName: "\(match.owner)/\(match.name)",
            endpoint: match.account.endpoint,
            candidates: candidates.map(\.identity)
        )
        guard let identity = await prompts.promptForRepositoryAccount(request) else {
            return nil
        }
        await accounts.reloadAccounts()
        return accounts.account(identity) ?? candidates.first { $0.identity == identity }
    }

    /// Associates a repository with what choosing its account found, and
    /// assigns it the account.
    func associate(_ id: RepositoryID, with assignment: RemoteRepositoryAssignment) {
        let account = assignment.account
        let gitHubRepository = assignment.apiRepository.map {
            upsertGitHubRepository(account.endpoint, $0, accountLogin: account.login)
        } ?? upsertGitHubRepositoryFromMatch(assignment.match)
        setGitHubRepository(gitHubRepository, for: id, accountLogin: account.login)
    }
}

/// Whether two logins are the same, ignoring case as GitHub does; nil is
/// the same only as nil.
public func isSameLogin(_ x: String?, _ y: String?) -> Bool {
    switch (x, y) {
    case (nil, nil): true
    case (let x?, let y?): JSCompat.caseInsensitiveEquals(x, y)
    default: false
    }
}

// MARK: - An account's repositories

/// A repository in the list on an account's server, for choosing which
/// repositories use the account (ported from desktop #23223,
/// lib/account-repositories.ts).
public struct AccountRepositoryChoice: Sendable, Equatable, Identifiable {
    public let id: RepositoryID
    /// The name the repository list shows.
    public let name: String
    /// Its GitHub repository: `owner/name`.
    public let fullName: String
    /// The login of the account it's assigned, nil without one.
    public let assignedLogin: String?

    public init(id: RepositoryID, name: String, fullName: String, assignedLogin: String?) {
        self.id = id
        self.name = name
        self.fullName = fullName
        self.assignedLogin = assignedLogin
    }
}

extension AppModel {
    /// The repositories in the list on `account`'s server, by name: the
    /// ones it can be assigned.
    public func repositoryChoices(for account: AccountIdentity) -> [AccountRepositoryChoice] {
        repositories
            .compactMap { record -> AccountRepositoryChoice? in
                guard let gitHubRepository = record.gitHubRepository, JSCompat.strictEquals(gitHubRepository.endpoint, account.endpoint) else {
                    return nil
                }
                return AccountRepositoryChoice(
                    id: record.id,
                    name: record.displayName,
                    fullName: gitHubRepository.fullName,
                    assignedLogin: record.accountLogin
                )
            }
            .sorted { JSCompat.caseInsensitiveCompare($0.name, $1.name) < 0 }
    }

    /// The choices that start checked for `account`: the repositories
    /// assigned to it, and, for an account that just signed in
    /// (`includingUnassigned`), those without an account.
    public func initialRepositorySelection(
        _ choices: [AccountRepositoryChoice],
        for account: AccountIdentity,
        includingUnassigned: Bool
    ) -> Set<RepositoryID> {
        Set(choices.filter { choice in
            choice.assignedLogin.map { isSameLogin($0, account.login) } ?? includingUnassigned
        }.map(\.id))
    }

    /// Makes `selected` the repositories on `account`'s server that use it:
    /// each one selected is assigned the account, and each one assigned to
    /// it that isn't selected is left without an account. Every other
    /// repository keeps its own, and no remote is changed.
    ///
    /// - Throws: `.precondition` when the account isn't signed in.
    public func setRepositories(_ selected: Set<RepositoryID>, for account: AccountIdentity) async throws(OperationError) {
        guard accounts.account(account) != nil else {
            throw OperationError(
                .precondition("@\(account.login) isn't signed in to \(friendlyHost(ofEndpoint: account.endpoint))."),
                operation: .assignAccount
            )
        }
        for choice in repositoryChoices(for: account) {
            let isAssigned = choice.assignedLogin.map { isSameLogin($0, account.login) } ?? false
            if selected.contains(choice.id), !isAssigned {
                try await updateRepositoryAccount(choice.id, login: account.login)
            } else if !selected.contains(choice.id), isAssigned {
                try await updateRepositoryAccount(choice.id, login: nil)
            }
        }
    }
}
