// Ported from desktop's managed-commit-identity-test.ts,
// accounts-store-test.ts (the identities), and account-repositories-test.ts,
// where they check behavior.
//
// The accounts' commit identities against real git and a mock GitHub: each
// follows its account's profile until the user edits it; a repository
// commits with its account's once the user chooses that, and with git's own
// otherwise; and choosing which repositories use an account.

@testable import EspalierCore
import EspalierCoreTestSupport
import EspalierSupport
import Foundation
import GitHubKit
import GitKit
import Testing
import TestSupport

@Suite("Commit identities", .offline, .hangGuard(minutes: 5)) @MainActor
struct CommitIdentitiesTests {
    let first = dotComAccount(login: "first", id: 11, token: "gho_first")
    let second = dotComAccount(login: "second", id: 12, token: "gho_second")

    private let joe = "\(TestEnvironment.authorName) <\(TestEnvironment.authorEmail)>"

    /// A harness with `accounts` signed in and `GET /repos/octocat/<name>`
    /// answered, for each of `repositories`, to the accounts whose logins
    /// are in `seeing`.
    private func harness(
        _ accounts: [Account],
        repositories: [String] = ["hello"],
        seeing: Set<String> = ["first"],
        responder: PromptCenter.Responder? = PromptResponder.failing()
    ) async throws -> AppHarness {
        let harness = try AppHarness(responder: responder)
        for account in accounts {
            try await harness.store(account)
        }
        harness.mockUsers(accounts)
        let tokens = Dictionary(uniqueKeysWithValues: accounts.map { ("Bearer \($0.token)", $0.login) })
        for name in repositories {
            harness.gitHub.on("GET", "/repos/octocat/\(name)") { request in
                guard let login = tokens[request.header("Authorization") ?? ""], seeing.contains(login) else {
                    return .json(["message": "Not Found"], status: 404)
                }
                return .json(encoding: apiFullRepository(name: name))
            }
        }
        return harness
    }

    /// An empty repository in a directory named `name`, whose origin is
    /// octocat's repository of that name (none when `onGitHub` is false).
    private func repository(_ name: String = "hello", onGitHub: Bool = true) async throws -> Repository {
        let path = POSIXPath.join(try createTempDirectory(), name)
        let result = try await Dugite.exec(["init", "--quiet", "--initial-branch=master", path], POSIXPath.dirname(path))
        try #require(result.exitCode == 0)
        let repository = Repository(path: path)
        if onGitHub {
            try await runGit(["remote", "add", "origin", "https://github.com/octocat/\(name).git"], repository)
        }
        return repository
    }

    private func add(_ repository: Repository, to app: AppModel) async throws -> RepositoryID {
        let id = try #require(try await app.addRepositories([repository.path]).added.first)
        await app.idle()
        return id
    }

    /// Commits a new file through the app and returns the commit's author
    /// and committer.
    private func commit(_ file: String, in model: RepositoryModel, _ local: Repository, _ harness: AppHarness) async throws -> (author: String, committer: String) {
        try harness.write(file, "\(file)\n", in: local)
        await model.refresh(.status, reason: .user)
        _ = try await model.commit.commit()
        return try await tipIdentities(local)
    }

    private func tipIdentities(_ local: Repository) async throws -> (author: String, committer: String) {
        let line = JSCompat.trim(try await runGit(["log", "-1", "--format=%an <%ae>|%cn <%ce>"], local))
        let parts = line.split(separator: "|").map(String.init)
        try #require(parts.count == 2)
        return (parts[0], parts[1])
    }

    private func name(_ app: AppModel, _ account: Account, _ name: String, _ email: String) {
        #expect(app.commitIdentities.update(account.identity, name: name, email: email))
    }

    // MARK: Identities

    @Test("an identity follows its account's profile until the user edits it, and outlives the account")
    func identitiesFollowProfiles() {
        func mona(name: String, email: String) -> Account {
            Account(
                login: "mona", endpoint: dotComEndpoint, token: "t",
                emails: [createMockAPIEmail(email)],
                avatarURL: "", id: 7, name: name, plan: "free", clientID: OAuthConfig.dotComClientID
            )
        }
        var identities = refreshedCommitIdentities([], from: [mona(name: "Mona", email: "mona@example.com")])
        #expect(identities == [AccountCommitIdentity(endpoint: dotComEndpoint, login: "mona", accountID: 7, name: "Mona", email: "mona@example.com")])

        // The user edits the name; then the profile's name and address change.
        identities[0].name = "M. Lisa"
        identities[0].nameOverridden = true
        identities = refreshedCommitIdentities(identities, from: [mona(name: "Mona Lisa", email: "lisa@example.com")])
        #expect(identities.map(\.name) == ["M. Lisa"])
        #expect(identities.map(\.email) == ["lisa@example.com"])

        // Signed out, with another account signed in.
        identities = refreshedCommitIdentities(identities, from: [second])
        #expect(identities.map(\.login) == ["mona", "second"])
        #expect(identities[0].name == "M. Lisa")
        #expect(identities[0].email == "lisa@example.com")
    }

    @Test("a renamed account keeps its identity, and another user who takes its login gets their own")
    func identitiesFollowRenames() {
        let edited = AccountCommitIdentity(
            endpoint: dotComEndpoint, login: "mona", accountID: 7, name: "M. Lisa", email: "mona@example.com", nameOverridden: true
        )

        let renamed = refreshedCommitIdentities([edited], from: [dotComAccount(login: "lisa", id: 7)])
        #expect(renamed.map(\.login) == ["lisa"])
        #expect(renamed.map(\.name) == ["M. Lisa"])

        let taken = refreshedCommitIdentities([edited], from: [dotComAccount(login: "mona", id: 8)])
        #expect(taken.map(\.accountID) == [8])
        #expect(taken.map(\.name) == ["mona"])
        #expect(taken.map(\.nameOverridden) == [false])
    }

    @Test("every signed-in account has an identity from its profile, and the choice and edits are stored")
    func identitiesAreStored() async throws {
        let harness = try await harness([first, second])
        let app = await harness.loadedAppWithAccounts()

        #expect(app.commitIdentities.mode == .git)
        #expect(app.commitIdentities.listedIdentities.map(\.login) == ["first", "second"])
        let profile = try #require(app.accounts.account(first.identity))
        let identity = try #require(app.commitIdentities.identity(for: first.identity))
        #expect(identity.name == profile.friendlyName)
        #expect(identity.email == lookupPreferredEmail(profile))
        #expect(identity.nameOverridden == false)

        app.commitIdentities.setMode(.accounts)
        #expect(app.commitIdentities.update(first.identity, email: "work@example.com"))
        let edited = try #require(app.commitIdentities.identity(for: first.identity))
        #expect(edited.email == "work@example.com")
        #expect(edited.emailOverridden)
        #expect(edited.nameOverridden == false)

        // Another launch reads them back.
        let relaunched = await harness.loadedAppWithAccounts()
        #expect(relaunched.commitIdentities.settings == app.commitIdentities.settings)
        #expect(relaunched.commitIdentities.mode == .accounts)
        await settle(app, harness)
        await settle(relaunched, harness)
    }

    nonisolated static let invalidEdits: [NamedCase<(name: String?, email: String?)>] = [
        NamedCase("an empty name", ("", nil)),
        NamedCase("a blank name", (" \t", nil)),
        NamedCase("a name of two lines", ("Mona\nLisa", nil)),
        NamedCase("a name git strips to nothing", ("<>", nil)),
        NamedCase("an empty email", (nil, "")),
        NamedCase("an email in angle brackets", (nil, "<mona@example.com>")),
        NamedCase("an email of two lines", (nil, "mona@example.com\nx")),
        NamedCase("a good name with a bad email", ("Mona", "")),
    ]

    @Test("refuses an edit git wouldn't take, and keeps the identity", arguments: invalidEdits)
    func refusesInvalidEdits(_ testCase: NamedCase<(name: String?, email: String?)>) async throws {
        let harness = try await harness([first])
        let app = await harness.loadedAppWithAccounts()
        let before = app.commitIdentities.settings

        #expect(app.commitIdentities.update(first.identity, name: testCase.value.name, email: testCase.value.email) == false)

        #expect(app.commitIdentities.settings == before)
        await settle(app, harness)
    }

    @Test("an edit for an account that never signed in changes nothing")
    func unknownAccountEdit() async throws {
        let harness = try await harness([first])
        let app = await harness.loadedAppWithAccounts()

        #expect(app.commitIdentities.update(second.identity, name: "Second") == false)

        #expect(app.commitIdentities.identity(for: second.identity) == nil)
        await settle(app, harness)
    }

    // MARK: Committing

    @Test("a repository commits with its account's identity once the user chooses that, and with git's otherwise")
    func commitsAsAccount() async throws {
        let harness = try await harness(
            [first, second],
            seeing: ["first", "second"],
            responder: PromptResponder.answering([.repositoryAccount(first.identity)])
        )
        let app = await harness.loadedAppWithAccounts()
        let local = try await repository()
        let model = try await harness.addAndSelect(local, to: app)
        #expect(model.record.accountLogin == "first")
        name(app, first, "First Person", "first@example.com")
        name(app, second, "Second Person", "second@example.com")

        // Git's own identity until the user chooses the accounts'.
        #expect(app.commitIdentities.source(for: model.record) == .gitConfiguration)
        var tip = try await commit("a.txt", in: model, local, harness)
        #expect(tip.author == joe)
        #expect(tip.committer == joe)

        app.commitIdentities.setMode(.accounts)
        tip = try await commit("b.txt", in: model, local, harness)
        #expect(tip.author == "First Person <first@example.com>")
        #expect(tip.committer == "First Person <first@example.com>")
        // The author the repository shows is the one it commits with.
        await app.idle()
        #expect(model.gitState.commitAuthor?.name == "First Person")
        #expect(model.gitState.commitAuthor?.email == "first@example.com")

        // An edit applies to the next commit.
        #expect(app.commitIdentities.update(first.identity, email: "work@example.com"))
        tip = try await commit("c.txt", in: model, local, harness)
        #expect(tip.author == "First Person <work@example.com>")

        // Another account for the repository.
        try await app.updateRepositoryAccount(model.id, login: "second")
        await app.idle()
        tip = try await commit("d.txt", in: model, local, harness)
        #expect(tip.author == "Second Person <second@example.com>")
        #expect(tip.committer == "Second Person <second@example.com>")
        await app.idle()
        #expect(model.gitState.commitAuthor?.email == "second@example.com")

        // No account: git's own.
        try await app.updateRepositoryAccount(model.id, login: nil)
        await app.idle()
        #expect(app.commitIdentities.source(for: model.record) == .gitConfiguration)
        tip = try await commit("e.txt", in: model, local, harness)
        #expect(tip.author == joe)

        // Back to git's configuration for every repository.
        try await app.updateRepositoryAccount(model.id, login: "first")
        await app.idle()
        app.commitIdentities.setMode(.git)
        tip = try await commit("f.txt", in: model, local, harness)
        #expect(tip.author == joe)
        #expect(tip.committer == joe)

        // Git's configuration was never written.
        #expect(try await Dugite.exec(["config", "--local", "--get-regexp", "^user\\."], local.path).stdout.isEmpty)
        await settle(app, harness)
    }

    @Test("an amend keeps the commit's author and is committed by the account")
    func amendKeepsAuthor() async throws {
        let harness = try await harness([first])
        let app = await harness.loadedAppWithAccounts()
        let local = try await repository()
        let model = try await harness.addAndSelect(local, to: app)
        name(app, first, "First Person", "first@example.com")
        _ = try await commit("a.txt", in: model, local, harness)

        app.commitIdentities.setMode(.accounts)
        try harness.write("b.txt", "b\n", in: local)
        await model.refresh(.status, reason: .user)
        model.commit.setAmending(try await getCommit(local, "HEAD"))
        model.commit.draft.summary = "Add both"
        _ = try await model.commit.commit()

        let tip = try await tipIdentities(local)
        #expect(tip.author == joe)
        #expect(tip.committer == "First Person <first@example.com>")
        #expect(JSCompat.trim(try await runGit(["rev-list", "--count", "HEAD"], local)) == "1")
        await settle(app, harness)
    }

    @Test("a signed-out account's repositories keep committing with its identity")
    func signedOutAccountKeepsIdentity() async throws {
        let harness = try await harness([first, second])
        let app = await harness.loadedAppWithAccounts()
        let local = try await repository()
        let model = try await harness.addAndSelect(local, to: app)
        name(app, first, "First Person", "first@example.com")
        app.commitIdentities.setMode(.accounts)

        try await app.accounts.signOut(first, confirmed: [.signOutAccount])
        await app.idle()

        #expect(model.record.accountLogin == "first")
        // Still listed, after the signed-in accounts, while a repository uses it.
        #expect(app.commitIdentities.listedIdentities.map(\.login) == ["second", "first"])
        let tip = try await commit("a.txt", in: model, local, harness)
        #expect(tip.author == "First Person <first@example.com>")

        // No repository uses it: it's kept, and no longer listed.
        try await app.updateRepositoryAccount(model.id, login: nil)
        #expect(app.commitIdentities.listedIdentities.map(\.login) == ["second"])
        #expect(app.commitIdentities.identity(for: first.identity)?.name == "First Person")
        await settle(app, harness)
    }

    @Test("a repository whose account has no identity can't commit, and can once the account signs in")
    func accountWithoutIdentity() async throws {
        let harness = try await harness([first])
        let earlier = await harness.loadedAppWithAccounts()
        let local = try await repository()
        _ = try await add(local, to: earlier)
        try await earlier.accounts.signOut(first, confirmed: [.signOutAccount])
        await settle(earlier, harness)
        // The assignment is from before identities were kept.
        harness.defaults.defaults.removeObject(forKey: PreferenceKey.commitIdentitySettings)

        let app = await harness.loadedAppWithAccounts()
        let model = try await harness.addAndSelect(local, to: app)
        #expect(model.record.accountLogin == "first")
        app.commitIdentities.setMode(.accounts)
        guard case .unavailable = app.commitIdentities.source(for: model.record) else {
            Issue.record("Expected no identity to use")
            return
        }

        try harness.write("a.txt", "a\n", in: local)
        await model.refresh(.status, reason: .user)
        let error = await #expect(throws: OperationError.self) {
            _ = try await model.commit.commit()
        }
        guard case .precondition? = error?.reason else {
            Issue.record("Expected a precondition, got \(String(describing: error))")
            return
        }
        #expect(error?.recoveries.contains { recovery in
            if case .openSettings(.git) = recovery { true } else { false }
        } == true)
        // Nothing was committed, and the change is still there to commit.
        #expect(try await runGit(["rev-list", "--all", "--count"], local) == "0\n")
        await model.refresh(.status, reason: .user)
        #expect(model.changes.workingDirectory.files.map(\.path) == ["a.txt"])

        try await harness.signIn([first], to: app)
        guard case .override = app.commitIdentities.source(for: model.record) else {
            Issue.record("Expected the account's identity")
            return
        }
        _ = try await model.commit.commit()
        #expect(try await runGit(["rev-list", "--all", "--count"], local) == "1\n")
        await settle(app, harness)
    }

    @Test("git in a repository's linked worktree commits as the repository's account, and elsewhere as git")
    func resolvesWorktrees() async throws {
        let harness = try await harness([first])
        let app = await harness.loadedAppWithAccounts()
        let local = try await repository()
        let model = try await harness.addAndSelect(local, to: app)
        name(app, first, "First Person", "first@example.com")
        app.commitIdentities.setMode(.accounts)
        _ = try await commit("a.txt", in: model, local, harness)
        let linked = POSIXPath.join(try createTempDirectory(), "linked")
        try await runGit(["worktree", "add", "-b", "feature", linked], local)
        await model.refresh(.full, reason: .user)
        await app.idle()

        let override = CommitIdentitySource.override(CommitIdentityOverride(name: "First Person", email: "first@example.com"))
        #expect(app.commitIdentities.source(atPath: local.path) == override)
        #expect(app.commitIdentities.source(atPath: linked) == override)
        #expect(app.commitIdentities.source(atPath: try createTempDirectory()) == .gitConfiguration)
        await settle(app, harness)
    }

    // MARK: An account's repositories

    @Test("offers an account the repositories on its server, and starts with its own or, after signing in, those without one")
    func repositoryChoices() async throws {
        let harness = try await harness([first, second], repositories: ["alpha", "Beta", "gamma"])
        let app = await harness.loadedAppWithAccounts()
        let alpha = try await add(try await repository("alpha"), to: app)
        let beta = try await add(try await repository("Beta"), to: app)
        let gamma = try await add(try await repository("gamma"), to: app)
        _ = try await add(try await repository("local", onGitHub: false), to: app)
        try await app.updateRepositoryAccount(gamma, login: nil)

        let choices = app.repositoryChoices(for: second.identity)
        #expect(choices.map(\.id) == [alpha, beta, gamma])
        #expect(choices.map(\.fullName) == ["octocat/alpha", "octocat/Beta", "octocat/gamma"])
        #expect(choices.map(\.assignedLogin) == ["first", "first", nil])

        #expect(app.initialRepositorySelection(choices, for: second.identity, includingUnassigned: false).isEmpty)
        #expect(app.initialRepositorySelection(choices, for: second.identity, includingUnassigned: true) == [gamma])
        #expect(app.initialRepositorySelection(choices, for: first.identity, includingUnassigned: false) == [alpha, beta])
        #expect(app.initialRepositorySelection(choices, for: first.identity, includingUnassigned: true) == [alpha, beta, gamma])
        // An account on another server is offered none of them.
        #expect(app.repositoryChoices(for: enterpriseAccount().identity).isEmpty)
        await settle(app, harness)
    }

    @Test("assigns the chosen repositories, clears its own that aren't chosen, and leaves other accounts' alone")
    func setRepositories() async throws {
        let harness = try await harness([first, second], repositories: ["alpha", "beta", "gamma"])
        let app = await harness.loadedAppWithAccounts()
        let alpha = try await add(try await repository("alpha"), to: app)
        let beta = try await add(try await repository("beta"), to: app)
        let gamma = try await add(try await repository("gamma"), to: app)
        try await app.updateRepositoryAccount(gamma, login: nil)

        // Takes one from the other account and one without an account.
        try await app.setRepositories([beta, gamma], for: second.identity)
        #expect([alpha, beta, gamma].map { app.record($0)?.accountLogin } == ["first", "second", "second"])

        // Drops one of its own; the other account's isn't chosen and stays.
        try await app.setRepositories([gamma], for: second.identity)
        #expect([alpha, beta, gamma].map { app.record($0)?.accountLogin } == ["first", nil, "second"])

        // None.
        try await app.setRepositories([], for: second.identity)
        #expect([alpha, beta, gamma].map { app.record($0)?.accountLogin } == ["first", nil, nil])

        // The list file has them for the next launch.
        await app.idle()
        let relaunched = await harness.loadedAppWithAccounts()
        #expect(relaunched.record(alpha)?.accountLogin == "first")
        #expect(relaunched.record(beta)?.accountLogin == nil)
        await settle(app, harness)
        await settle(relaunched, harness)
    }

    @Test("refuses to choose repositories for an account that isn't signed in")
    func setRepositoriesSignedOut() async throws {
        let harness = try await harness([first], repositories: ["alpha"])
        let app = await harness.loadedAppWithAccounts()
        let alpha = try await add(try await repository("alpha"), to: app)

        let error = await #expect(throws: OperationError.self) {
            try await app.setRepositories([alpha], for: second.identity)
        }

        guard case .precondition? = error?.reason else {
            Issue.record("Expected a precondition, got \(String(describing: error))")
            return
        }
        #expect(app.record(alpha)?.accountLogin == "first")
        await settle(app, harness)
    }
}
