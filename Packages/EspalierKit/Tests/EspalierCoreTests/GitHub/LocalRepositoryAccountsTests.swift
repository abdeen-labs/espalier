// Ported from desktop/app/test/unit/repository-account-test.ts, the tests
// desktop #23255 added.
//
// The account of a repository without a GitHub repository, against a mock
// GitHub and the real credential helper: it's on any server and lends
// nothing to GitHub's API or to Git; a GitHub repository on its server keeps
// it, and one on another server clears it, whether a refresh or Git asking
// for credentials finds the remote; and signing out counts and clears it.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import Testing
import TestSupport

@Suite("Accounts of repositories without a GitHub repository", .offline, .hangGuard(minutes: 5)) @MainActor
struct LocalRepositoryAccountsTests {
    let first = dotComAccount(login: "first", id: 11, token: "gho_first")
    let enterprise = enterpriseAccount()

    /// A harness with `first` and `enterprise` signed in, their launch
    /// refresh answered, and `GET /repos/octocat/hello` answered with
    /// `first`'s token only.
    private func harness() async throws -> AppHarness {
        let harness = try AppHarness()
        try await harness.store(first, enterprise)
        harness.mockUsers([first])
        harness.mockUser(enterprise.login, id: enterprise.id, prefix: "/api/v3")
        let token = "Bearer \(first.token)"
        harness.gitHub.on("GET", "/repos/octocat/hello") { request in
            guard request.header("Authorization") == token else {
                return .json(["message": "Not Found"], status: 404)
            }
            return .json(encoding: apiFullRepository(permissions: APIRepositoryPermissions(admin: true, push: true, pull: true)))
        }
        return harness
    }

    /// A repository without a remote, added and selected, and assigned
    /// `account`.
    private func localRepository(assigned account: Account, in app: AppModel, _ harness: AppHarness) async throws -> (Repository, RepositoryModel) {
        let local = try setupEmptyRepository()
        let model = try await harness.addAndSelect(local, to: app)
        try await app.updateRepositoryAccount(model.id, login: account.login, endpoint: account.endpoint)
        await app.idle()
        #expect(model.record.gitHubRepository == nil)
        #expect(model.record.accountIdentity == account.identity)
        return (local, model)
    }

    // MARK: Assigning

    @Test("takes an account on any server, keeps it across launches, and lends it to neither GitHub's API nor Git")
    func assignsOnAnyServer() async throws {
        let harness = try await harness()
        let app = await harness.loadedAppWithAccounts()
        let model = try await harness.addAndSelect(try setupEmptyRepository(), to: app)

        try await app.updateRepositoryAccount(model.id, login: "FIRST", endpoint: dotComEndpoint)
        #expect(model.record.accountIdentity == first.identity)
        #expect(model.record.accountLogin == "first")
        #expect(model.record.accountEndpoint == dotComEndpoint)
        // Nothing that needs a GitHub repository takes it.
        #expect(app.accounts.account(for: model.record) == nil)
        #expect(TrampolineRepository(model.record).accountLogin == nil)

        try await app.updateRepositoryAccount(model.id, login: enterprise.login, endpoint: enterpriseEndpoint)
        #expect(model.record.accountIdentity == enterprise.identity)

        // A login without its server, and an account that isn't signed in,
        // change nothing.
        for (login, endpoint) in [("first", String?.none), ("someone", Optional(dotComEndpoint))] {
            let error = await #expect(throws: OperationError.self) {
                try await app.updateRepositoryAccount(model.id, login: login, endpoint: endpoint)
            }
            guard case .precondition? = error?.reason else {
                Issue.record("Expected a precondition, got \(String(describing: error))")
                return
            }
            #expect(model.record.accountIdentity == enterprise.identity)
        }

        await app.idle()
        let relaunched = await harness.loadedAppWithAccounts()
        #expect(relaunched.record(model.id)?.accountIdentity == enterprise.identity)
        #expect(relaunched.record(model.id)?.gitHubRepository == nil)

        try await app.updateRepositoryAccount(model.id, login: nil)
        #expect(model.record.accountLogin == nil)
        #expect(model.record.accountEndpoint == nil)
        await settle(relaunched, harness)
        await settle(app, harness)
    }

    // MARK: Attaching a GitHub repository

    nonisolated static let attachments: [NamedCase<(account: String, keeps: Bool)>] = [
        NamedCase("an account on the remote's server is kept", (account: "first", keeps: true)),
        NamedCase("an account on another server is cleared", (account: "enterprise", keeps: false)),
    ]

    @Test("a GitHub remote found by a refresh keeps the account on its server, and clears one on another", arguments: attachments)
    func attachingKeepsOrClears(_ testCase: NamedCase<(account: String, keeps: Bool)>) async throws {
        let harness = try await harness()
        let app = await harness.loadedAppWithAccounts()
        let account = testCase.value.account == "first" ? first : enterprise
        let (local, model) = try await localRepository(assigned: account, in: app, harness)

        try await runGit(["remote", "add", "origin", "https://github.com/octocat/hello.git"], local)
        await app.refreshGitHubAssociation(model.id)

        let gitHubRepository = try #require(model.record.gitHubRepository)
        #expect(gitHubRepository.endpoint == dotComEndpoint)
        #expect(model.record.accountEndpoint == nil)
        let requests = harness.gitHub.requests("GET", "/repos/octocat/hello")
        if testCase.value.keeps {
            #expect(model.record.accountIdentity == first.identity)
            #expect(app.accounts.account(for: model.record)?.identity == first.identity)
            // GitHub was asked with the account, and its row is the account's.
            #expect(requests.last?.header("Authorization") == "Bearer \(first.token)")
            #expect(gitHubRepository.permissions == .admin)
            #expect(app.gitHubRepositories[gitHubRepository.dbID]?.accountLogin == "first")
        } else {
            #expect(model.record.accountLogin == nil)
            #expect(model.record.accountIdentity == nil)
            #expect(requests.isEmpty)
        }

        // The remote moves to another server: the GitHub repository goes
        // with its account, and the account doesn't come back.
        try await runGit(["remote", "set-url", "origin", "https://github.example.com/team/tool.git"], local)
        await app.refreshGitHubAssociation(model.id)
        #expect(model.record.gitHubRepository?.endpoint == enterpriseEndpoint)
        #expect(model.record.accountLogin == nil)
        #expect(model.record.accountEndpoint == nil)
        await settle(app, harness)
    }

    // MARK: Credentials

    nonisolated static let credentialCases: [NamedCase<(account: String, remote: String, lent: Bool)>] = [
        NamedCase(
            "a GitHub.com remote, the account's server: associated, then its token",
            (account: "first", remote: "https://github.com/octocat/hello.git", lent: true)
        ),
        NamedCase(
            "a GitHub.com remote, the account on another server: associated without it, no token",
            (account: "enterprise", remote: "https://github.com/octocat/hello.git", lent: false)
        ),
        NamedCase(
            "a remote that isn't GitHub's: no token",
            (account: "first", remote: "https://gitlab.example.com/octocat/hello.git", lent: false)
        ),
    ]

    @Test("Git asking credentials for a remote the repository has before Espalier records a GitHub repository", arguments: credentialCases)
    func credentialsBeforeAssociation(_ testCase: NamedCase<(account: String, remote: String, lent: Bool)>) async throws {
        let harness = try await harness()
        let app = await harness.loadedAppWithAccounts()
        let account = testCase.value.account == "first" ? first : enterprise
        let (local, model) = try await localRepository(assigned: account, in: app, harness)
        try await runGit(["remote", "add", "origin", testCase.value.remote], local)
        let host = try #require(URL(string: testCase.value.remote)?.host())

        let output = try await credential(forHost: host, at: local.path, app, harness)

        let tokens = [first.token, enterprise.token].filter { output?.contains($0) == true }
        #expect(tokens == (testCase.value.lent ? [first.token] : []))
        if testCase.value.lent {
            #expect(output?.contains("username=first\n") == true)
            // The repository is on GitHub, with the account, before the
            // token is lent.
            #expect(model.record.gitHubRepository?.endpoint == dotComEndpoint)
            #expect(model.record.accountIdentity == first.identity)
        } else if host == "github.com" {
            #expect(model.record.gitHubRepository?.endpoint == dotComEndpoint)
            #expect(model.record.accountIdentity == nil)
        } else {
            // Not GitHub's: it stays without a GitHub repository, with its
            // account.
            #expect(model.record.gitHubRepository == nil)
            #expect(model.record.accountIdentity == account.identity)
        }
        await settle(app, harness)
    }

    /// What the credential helper prints for a background `get` on
    /// `https://<host>` from git running at `path`, with the app's accounts
    /// and repositories.
    private func credential(forHost host: String, at path: String, _ app: AppModel, _ harness: AppHarness) async throws -> String? {
        let provider = AccountsTrampolineProvider(harness.environment.accountsStore, runtime: harness.gitHub.runtime)
        provider.attach(to: app)
        let defaults = try TemporaryDefaults()
        defer { defaults.remove() }
        let helper = TrampolineCredentialHelper(
            invocation: TrampolineInvocation(path: path, isBackgroundTask: true, runtime: TestEnvironment.runtime),
            store: provider,
            prompter: TestPrompter(),
            genericGitAuth: GenericGitAuth(secrets: InMemorySecretStore(), defaults: defaults.defaults),
            useExternalCredentialHelper: { false }
        )
        return await helper.handle(TrampolineCredentialHelperTests.getCommand, stdin: "protocol=https\nhost=\(host)\n")
    }

    // MARK: Signing out

    @Test("signing out of the account counts the repository, and can clear its account")
    func signOutClears() async throws {
        let harness = try await harness()
        let app = await harness.loadedAppWithAccounts()
        let (_, model) = try await localRepository(assigned: first, in: app, harness)

        let error = await #expect(throws: OperationError.self) {
            try await app.accounts.signOut(first)
        }
        guard case .confirmationRequired(let confirmation)? = error?.reason else {
            Issue.record("Expected a confirmation, got \(String(describing: error))")
            return
        }
        #expect(confirmation.details == .account(login: "first", server: "GitHub.com", repositoryCount: 1))

        try await app.accounts.signOut(first, confirmed: [.signOutAccount], clearingAssignments: true)

        #expect(model.record.accountLogin == nil)
        #expect(model.record.accountEndpoint == nil)
        await settle(app, harness)
    }
}
